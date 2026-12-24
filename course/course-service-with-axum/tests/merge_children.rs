//! A merge moves the duplicate's instances, syllabus sections and links to the
//! survivor (spec FR-8, repo `tasks.md` UPD-5). It left them all behind, so
//! the instances answered `404` with the deleted course.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test merge_children -- --ignored`.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use course_service::api::rest::AppState;
use course_service::models::{Course, CourseLink, LinkType};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

async fn call(app: &axum::Router, method: &str, uri: &str, body: &Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn instance(app: &axum::Router, course: Uuid, name: &str) -> Uuid {
    let (status, created) = call(
        app,
        "POST",
        &format!("/api/courses/{course}/instances"),
        &json!({ "id": Uuid::nil(), "course_id": course, "name": name, "status": "scheduled" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created["id"].as_str().unwrap().parse().unwrap()
}

/// Store a syllabus section. No route writes one yet (spec T-28).
async fn section(state: &AppState, course: Uuid, parent: Option<Uuid>) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO syllabus_sections (course_id, parent_id, name, position)
         VALUES ($1, $2, 'Section', 0) RETURNING id",
    )
    .bind(course)
    .bind(parent)
    .fetch_one(&state.db)
    .await
    .unwrap()
}

/// The ids `sql` selects for `course`, sorted.
async fn ids(state: &AppState, sql: &'static str, course: Uuid) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = sqlx::query_scalar(sql)
        .bind(course)
        .fetch_all(&state.db)
        .await
        .unwrap();
    ids.sort();
    ids
}

fn sorted(mut ids: Vec<Uuid>) -> Vec<Uuid> {
    ids.sort();
    ids
}

const INSTANCES: &str = "SELECT id FROM course_instances WHERE course_id = $1";
const SECTIONS: &str = "SELECT id FROM syllabus_sections WHERE course_id = $1";

fn link(other: Uuid, link_type: LinkType) -> CourseLink {
    CourseLink {
        other_course_id: other,
        link_type,
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_moves_instances_sections_and_links() {
    let (app, state) = common::boot().await;
    let shared = common::seed_course(&state, &common::unique_name("Shared")).await;
    let only = common::seed_course(&state, &common::unique_name("Only")).await;
    let mut kept = Course::new(common::unique_name("Kept"));
    kept.links = vec![link(shared, LinkType::Prerequisite)];
    let main = common::seed_full_course(&state, &kept).await;
    let mut gone = Course::new(common::unique_name("Gone"));
    gone.links = vec![
        // The survivor's already; its own row stands.
        link(shared, LinkType::Prerequisite),
        link(only, LinkType::Successor),
        // Would point the survivor at itself.
        link(main, LinkType::Seealso),
    ];
    let duplicate = common::seed_full_course(&state, &gone).await;

    let own = instance(&app, main, "Own cohort").await;
    let moved = instance(&app, duplicate, "Moved cohort").await;
    let withdrawn = instance(&app, duplicate, "Withdrawn cohort").await;
    let (status, _) = call(
        &app,
        "DELETE",
        &format!("/api/courses/{duplicate}/instances/{withdrawn}"),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let own_section = section(&state, main, None).await;
    let parent = section(&state, duplicate, None).await;
    let child = section(&state, duplicate, Some(parent)).await;

    let (status, answer) = call(
        &app,
        "POST",
        "/api/courses/merge",
        &json!({ "main_course_id": main, "duplicate_course_id": duplicate }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // The survivor lists its own instance and the moved one, whole.
    let (status, listed) = call(
        &app,
        "GET",
        &format!("/api/courses/{main}/instances"),
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let mut names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Moved cohort", "Own cohort"]);
    assert_eq!(ids(&state, INSTANCES, main).await, sorted(vec![own, moved]));
    // A deleted instance stays with the deleted course.
    assert_eq!(ids(&state, INSTANCES, duplicate).await, [withdrawn]);

    assert_eq!(
        ids(&state, SECTIONS, main).await,
        sorted(vec![own_section, parent, child])
    );
    let child_parent: Option<Uuid> =
        sqlx::query_scalar("SELECT parent_id FROM syllabus_sections WHERE id = $1")
            .bind(child)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(child_parent, Some(parent), "the outline keeps its shape");

    let links = answer["main_course"]["links"].as_array().unwrap();
    for expected in [
        json!({ "other_course_id": shared, "link_type": "prerequisite" }),
        json!({ "other_course_id": only, "link_type": "successor" }),
        json!({ "other_course_id": duplicate, "link_type": "replaces" }),
    ] {
        assert!(links.contains(&expected), "{expected} in {links:?}");
    }
    assert_eq!(links.len(), 3, "{links:?}");

    // The answer and the stored history row both say what moved.
    let stored: Value = sqlx::query_scalar(
        "SELECT transferred_data FROM course_merge_records WHERE duplicate_course_id = $1",
    )
    .bind(duplicate)
    .fetch_one(&state.db)
    .await
    .unwrap();
    for data in [&answer["merge_record"]["transferred_data"], &stored] {
        assert_eq!(data["instances_moved"], json!([moved]), "{data}");
        assert_eq!(
            data["syllabus_sections_moved"],
            json!(sorted(vec![parent, child])),
            "{data}"
        );
        assert_eq!(data["links_added"], 1, "{data}");
    }
}
