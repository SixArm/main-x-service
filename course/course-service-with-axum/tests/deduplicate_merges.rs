//! The batch scan's automatic merges: a survivor keeps what every merge gave
//! it, each merge emits `merged`, and a pair one side of which has just been
//! deleted is skipped.
//!
//! In its own binary because the event transport is read from the environment
//! once per process.
//!
//! `#[ignore]`d: boots the app against Postgres.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use course_service::models::course::Course;
use course_service::models::identifier::{CourseIdentifier, IdentifierType};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

async fn boot() -> (axum::Router, course_service::api::rest::AppState) {
    // SAFETY: the DB-gated suites run with `--test-threads=1`
    // (`ci-check.sh test-db`), so no other thread reads the environment
    // concurrently with this write.
    unsafe {
        std::env::set_var("COURSE_EVENT_TRANSPORT", "outbox");
    }
    common::boot().await
}

/// A course named `name` with the DOI `doi` and one keyword.
fn course(name: &str, doi: &str, keyword: &str) -> Course {
    let mut course = Course::new(name);
    course.identifiers = vec![CourseIdentifier {
        property_id: IdentifierType::Doi,
        value: doi.into(),
        name: None,
        url: None,
    }];
    course.keywords = vec![keyword.into()];
    course
}

async fn deduplicate(app: axum::Router) -> Value {
    let request = json!({
        // As high as the merge threshold, so no unrelated pair is queued.
        "threshold": 0.95,
        "max_candidates": 10,
        "auto_merge_threshold": 0.95,
    });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/courses/deduplicate")
                .header("content-type", "application/json")
                .body(Body::from(request.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let body: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// Each candidate was folded into the scan's page copy of the survivor, so
/// the second merge overwrote what the first had transferred. The merge
/// was also an update and a delete, which emit no `merged` outbox row.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_survivor_of_two_merges_keeps_both_and_each_emits_merged() {
    let (app, state) = boot().await;
    let name = common::unique_name("TwoDuplicates");
    let doi = format!("10.5555/{}", Uuid::new_v4().simple());
    let mut ids = Vec::new();
    for keyword in ["one", "two", "three"] {
        ids.push(common::seed_full_course(&state, &course(&name, &doi, keyword)).await);
    }
    for id in &ids {
        state
            .course_repository
            .create_instance(
                &serde_json::from_value(json!({
                    "id": Uuid::new_v4(), "course_id": id, "status": "scheduled",
                }))
                .expect("an instance"),
            )
            .await
            .expect("seed an instance");
    }
    let merged_total = &course_service::metrics::Metrics::global().course_merged_total;
    let before = merged_total.get();

    let answer = deduplicate(app).await;
    // The scan covers the whole database, so other pairs may merge too.
    let auto_merged = answer["auto_merged"].as_f64().expect("a count");
    assert!(auto_merged >= 2.0, "{answer}");
    assert!(
        merged_total.get() - before >= auto_merged,
        "each automatic merge is counted in course_merged_total"
    );

    let mut alive = Vec::new();
    for id in &ids {
        alive.extend(state.course_repository.get_by_id(id).await.expect("read"));
    }
    assert_eq!(alive.len(), 1, "one survivor");
    let survivor = &alive[0];
    let mut keywords = survivor.keywords.clone();
    keywords.sort();
    assert_eq!(keywords, ["one", "three", "two"]);
    let instances = state
        .course_repository
        .list_instances(&survivor.id)
        .await
        .expect("instances");
    assert_eq!(instances.len(), 3, "the merged courses' instances moved");

    let merged = course_service::db::outbox::rows_for(&state.db, survivor.id, "merged")
        .await
        .expect("outbox rows");
    let mut from: Vec<String> = merged
        .iter()
        .filter_map(|row| row.payload["merged_from"].as_str().map(str::to_string))
        .collect();
    from.sort();
    let mut duplicates: Vec<String> = ids
        .iter()
        .filter(|id| **id != survivor.id)
        .map(Uuid::to_string)
        .collect();
    duplicates.sort();
    assert_eq!(from, duplicates, "one `merged` row for each duplicate");
}

/// Scan while `editor` holds its uncommitted edits, commit them once Postgres
/// reports the scan's merge waiting on a row lock, and return the answer.
async fn scan_while_editing(
    app: axum::Router,
    state: &course_service::api::rest::AppState,
    editor: sqlx::Transaction<'static, sqlx::Postgres>,
) -> Value {
    let scan = tokio::spawn(deduplicate(app));
    // Wait, up to a minute, until Postgres reports a backend waiting on
    // a lock.
    let mut blocked = false;
    for _ in 0..1200 {
        if scan.is_finished() {
            break;
        }
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&state.db)
        .await
        .expect("activity");
        if waiting > 0 {
            blocked = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    editor.commit().await.expect("commit");
    let body = scan.await.expect("scan");

    assert!(blocked, "the scan never reached the merge");
    body
}

/// A course deleted while the scan is merging it is not merged, and the
/// other course is left as it was.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_pair_whose_course_was_just_deleted_is_skipped() {
    let (app, state) = boot().await;
    let name = common::unique_name("DeletedMeanwhile");
    let doi = format!("10.5555/{}", Uuid::new_v4().simple());
    let kept = common::seed_full_course(&state, &course(&name, &doi, "kept")).await;
    let gone = common::seed_full_course(&state, &course(&name, &doi, "gone")).await;

    let mut deleter = state.db.begin().await.expect("begin");
    sqlx::query("UPDATE courses SET active = false, deleted_at = now() WHERE id = $1")
        .bind(gone)
        .execute(&mut *deleter)
        .await
        .expect("delete");
    let body = scan_while_editing(app, &state, deleter).await;

    for list in ["auto_merged_items", "review_items"] {
        assert!(
            !body[list].to_string().contains(&gone.to_string()),
            "{list} holds the deleted course: {body}"
        );
    }
    let deleted = state
        .course_repository
        .get_by_id(&gone)
        .await
        .expect("read");
    assert!(deleted.is_none(), "still deleted");
    let kept = state
        .course_repository
        .get_by_id(&kept)
        .await
        .expect("read")
        .expect("the other course survives");
    assert_eq!(kept.keywords, ["kept"], "and is unchanged");
}

/// The scan judged the pair proven, then one course's DOI was corrected
/// before the merge locked it. The merge judges the pair again on what it
/// read under the lock, so nothing is merged and the pair waits for a person.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_pair_edited_out_of_proof_is_queued_instead() {
    let (app, state) = boot().await;
    let name = common::unique_name("EditedMeanwhile");
    let doi = format!("10.5555/{}", Uuid::new_v4().simple());
    let mut ids = Vec::new();
    for keyword in ["one", "two"] {
        ids.push(common::seed_full_course(&state, &course(&name, &doi, keyword)).await);
    }

    let mut editor = state.db.begin().await.expect("begin");
    for sql in [
        "UPDATE courses SET description = 'corrected' WHERE id = $1",
        "UPDATE course_identifiers SET value = '10.5555/corrected-' || $1::text
         WHERE course_id = $1",
    ] {
        let done = sqlx::query(sql)
            .bind(ids[1])
            .execute(&mut *editor)
            .await
            .expect("edit");
        assert_eq!(done.rows_affected(), 1, "{sql}");
    }
    let body = scan_while_editing(app, &state, editor).await;

    let ours = |list: &str| -> Vec<Value> {
        let items = body[list].as_array().expect("a list");
        items
            .iter()
            .filter(|item| {
                ids.iter()
                    .all(|id| item.to_string().contains(&id.to_string()))
            })
            .cloned()
            .collect()
    };
    assert!(ours("auto_merged_items").is_empty(), "{body}");
    let queued = ours("review_items");
    assert_eq!(queued.len(), 1, "the pair is queued: {body}");
    assert_eq!(queued[0]["status"], "Pending", "{queued:?}");
    assert_eq!(
        queued[0]["evidence"]["strength"], "contradicted",
        "with the evidence that stopped the merge: {queued:?}"
    );
    for (id, keyword) in ids.iter().zip(["one", "two"]) {
        let kept = state.course_repository.get_by_id(id).await.expect("read");
        let kept = kept.expect("both courses survive");
        assert_eq!(kept.keywords, [keyword], "nothing was folded in");
    }
    let recorded: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM course_merge_records WHERE main_course_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_one(&state.db)
    .await
    .expect("history");
    assert_eq!(recorded, 0, "no merge is on record");
}
