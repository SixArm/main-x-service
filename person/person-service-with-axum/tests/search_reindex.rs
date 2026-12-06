//! `task search_reindex` restores records missing from the search index
//! (AUD-M14). Its own binary: it replaces the whole test index.
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa::task::{Tasks, Vars};
use axa_test::prelude::*;
use person_service::app::App;
use person_service::config::Config;
use person_service::db::{AuditContext, PersonRepository, PgPersonRepository};
use person_service::models::{Gender, HumanName, Person};
use person_service::search::SearchEngine;

fn hits(word: &str) -> Vec<String> {
    let config = Config::from_env().expect("config");
    let mut ids = SearchEngine::new(&config.search.index_path)
        .expect("open the index")
        .search(word, 100)
        .expect("search");
    ids.sort();
    ids
}

/// Wait for the background search sync (AUD-G9) to have applied the writes.
async fn settled(word: &str, kept: &str) {
    for _ in 0..150 {
        if hits(word) == [kept] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("the search sync did not settle: {:?}", hits(word));
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with: cargo test --test search_reindex -- --ignored"]
async fn the_task_restores_missing_records_and_drops_deleted_and_inactive_ones() {
    request::<App, _, _>(|_request, ctx| async move {
        let repository = PgPersonRepository::new(ctx.db.clone());
        // A name no earlier run used, so the index cannot already hold it.
        let word = format!("zq{}", uuid::Uuid::new_v4().simple());
        let named = |given: &str| {
            Person::new(
                HumanName {
                    use_type: None,
                    family: word.clone(),
                    given: vec![given.to_string()],
                    prefix: vec![],
                    suffix: vec![],
                },
                Gender::Unknown,
            )
        };
        let audit = AuditContext::default();
        // To be left out of the index, as a refused index write would.
        let kept = repository
            .create(&named("Kept"), &audit)
            .await
            .expect("create");
        // To be left in the index after its delete.
        let gone = repository
            .create(&named("Gone"), &audit)
            .await
            .expect("create");
        // To be left in the index after it is saved as inactive.
        let mut dormant = repository
            .create(&named("Dormant"), &audit)
            .await
            .expect("create");
        repository.delete(&gone.id, &audit).await.expect("delete");
        let was_active = dormant.clone();
        dormant.active = false;
        repository.update(&dormant, &audit).await.expect("update");
        let mut stale = vec![gone.id.to_string(), dormant.id.to_string()];
        stale.sort();
        // The sync indexes these writes too. Let it finish, then put the index
        // out of step: it does not come back to a change it has applied.
        settled(&word, &kept.id.to_string()).await;
        let config = Config::from_env().expect("config");
        let engine = SearchEngine::new(&config.search.index_path).expect("open the index");
        engine.delete_person(&kept.id.to_string()).expect("unindex");
        engine
            .index_persons(&[gone.clone(), was_active])
            .expect("index");
        drop(engine);
        assert_eq!(hits(&word), stale, "before");

        let mut tasks = Tasks::default();
        App::register_tasks(&mut tasks);
        tasks
            .run("search_reindex", &ctx, &Vars::from_cli_args(Vec::new()))
            .await
            .expect("search_reindex");

        assert_eq!(hits(&word), vec![kept.id.to_string()], "after");
    })
    .await;
}
