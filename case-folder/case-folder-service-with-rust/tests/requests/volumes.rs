use axa_test::prelude::*;
use case_folder_service_with_rust::app::App;
use serial_test::serial;

/// Pins: `POST /api/volumes` creates an empty volume (`201` + `Location`,
/// status `in-cabinet`, 0 folders) and `GET /api/volumes/{id}` shows it
/// with empty folders and history.
#[tokio::test]
#[serial]
async fn create_and_show_volume() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cab = super::seed_location_chain("Cabinet V1");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");

        let response = request
            .post("/api/volumes")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919",
                "title": "Alice Johnson — Vol 1",
                "cabinet_id": cab.id.to_string(),
            }))
            .await;
        assert_eq!(response.status_code(), 201);
        let location = response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(location.starts_with("/api/volumes/"));
        let body: serde_json::Value = response.json();
        assert_eq!(body["title"], "Alice Johnson — Vol 1");
        assert_eq!(body["status"], "in-cabinet");
        assert_eq!(body["folder_count"], 0);

        let id = body["id"].as_str().unwrap();
        let show = request.get(&format!("/api/volumes/{id}")).await;
        assert_eq!(show.status_code(), 200);
        let sbody: serde_json::Value = show.json();
        assert_eq!(sbody["folders"].as_array().unwrap().len(), 0);
        assert_eq!(sbody["history"].as_array().unwrap().len(), 0);
    })
    .await;
}

/// Pins: creating a volume for an NHS number with no patient record is
/// rejected `422` with a per-field `errors.nhs_number` message.
#[tokio::test]
#[serial]
async fn create_volume_for_unknown_patient_returns_422() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let response = request
            .post("/api/volumes")
            .json(&serde_json::json!({ "nhs_number": "943 476 5919", "title": "Orphan" }))
            .await;
        assert_eq!(response.status_code(), 422);
        let body: serde_json::Value = response.json();
        assert!(body["errors"]["nhs_number"].is_string());
    })
    .await;
}

/// Pins volume membership: assigning a same-patient folder succeeds,
/// assigning a different patient's folder is rejected `422`, and
/// removing a folder empties the volume again.
#[tokio::test]
#[serial]
async fn assign_and_remove_folder() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cab = super::seed_location_chain("Cabinet V2");
        let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let folder = super::seed_folder(&alice, "General", Some(&cab));
        let created = request
            .post("/api/volumes")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919", "title": "Alice — Vol 1", "cabinet_id": cab.id.to_string(),
            }))
            .await;
        assert_eq!(created.status_code(), 201);
        let id = created.json::<serde_json::Value>()["id"]
            .as_str()
            .unwrap()
            .to_string();

        // Assign.
        let assigned = request
            .post(&format!("/api/volumes/{id}/folders"))
            .json(&serde_json::json!({ "folder_id": folder.id.to_string() }))
            .await;
        assert_eq!(assigned.status_code(), 200);
        let abody: serde_json::Value = assigned.json();
        let titles: Vec<&str> = abody["folders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["General"]);
        assert_eq!(abody["folder_count"], 1);

        // A different patient's folder is rejected.
        let bob = super::seed_patient_in_main_patient_service("987 654 3210", "Bob Smith");
        let bob_folder = super::seed_folder(&bob, "General", Some(&cab));
        let rejected = request
            .post(&format!("/api/volumes/{id}/folders"))
            .json(&serde_json::json!({ "folder_id": bob_folder.id.to_string() }))
            .await;
        assert_eq!(rejected.status_code(), 422);

        // Remove.
        let removed = request
            .delete(&format!("/api/volumes/{id}/folders/{}", folder.id))
            .await;
        assert_eq!(removed.status_code(), 200);
        let rbody: serde_json::Value = removed.json();
        assert_eq!(rbody["folders"].as_array().unwrap().len(), 0);
    })
    .await;
}

/// Pins: `PATCH /api/volumes/{id}` renames the volume's title.
#[tokio::test]
#[serial]
async fn rename_volume() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cab = super::seed_location_chain("Cabinet V3");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let created = request
            .post("/api/volumes")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919", "title": "Original", "cabinet_id": cab.id.to_string(),
            }))
            .await;
        assert_eq!(created.status_code(), 201);
        let id = created.json::<serde_json::Value>()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let renamed = request
            .patch(&format!("/api/volumes/{id}"))
            .json(&serde_json::json!({ "title": "Renamed Vol" }))
            .await;
        assert_eq!(renamed.status_code(), 200);
        let body: serde_json::Value = renamed.json();
        assert_eq!(body["title"], "Renamed Vol");
    })
    .await;
}

/// Pins: `POST /api/volumes/{id}/move` relocates every member folder to
/// the target cabinet (verified in the Thing stub) and records one move
/// event per member folder in the Event stub.
#[tokio::test]
#[serial]
async fn move_volume_relocates_every_member() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let from = super::seed_location_chain("Cabinet VM-from");
        let to = super::seed_location_chain("Cabinet VM-to");
        let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let f1 = super::seed_folder(&alice, "General", Some(&from));
        let f2 = super::seed_folder(&alice, "Maternity", Some(&from));
        let created = request
            .post("/api/volumes")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919", "title": "Alice — Vol 1", "cabinet_id": from.id.to_string(),
            }))
            .await;
        assert_eq!(created.status_code(), 201);
        let id = created.json::<serde_json::Value>()["id"]
            .as_str()
            .unwrap()
            .to_string();

        for f in [&f1, &f2] {
            let r = request
                .post(&format!("/api/volumes/{id}/folders"))
                .json(&serde_json::json!({ "folder_id": f.id.to_string() }))
                .await;
            assert_eq!(r.status_code(), 200);
        }

        let moved = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&serde_json::json!({
                "to_cabinet_id": to.id.to_string(),
                "moved_by": "Joe Porter",
            }))
            .await;
        assert_eq!(moved.status_code(), 200);
        let body: serde_json::Value = moved.json();
        // Every member folder now reports the destination cabinet.
        for folder in body["folders"].as_array().unwrap() {
            assert_eq!(folder["status"], "in-cabinet");
            assert!(folder["cabinet_label"]
                .as_str()
                .unwrap()
                .contains("Cabinet VM-to"));
        }

        // Both folders were physically relocated in the Thing service.
        let folders = super::main_thing_service().snapshot();
        for fid in [f1.id, f2.id] {
            let f = folders.iter().find(|f| f.id == fid).unwrap();
            assert_eq!(f.cabinet_id, Some(to.id));
        }

        // One move event recorded per member folder.
        let events = super::main_event_service().snapshot();
        assert!(events.iter().any(|e| e.folder_id == f1.id && e.to_cabinet_id == Some(to.id)));
        assert!(events.iter().any(|e| e.folder_id == f2.id && e.to_cabinet_id == Some(to.id)));
    })
    .await;
}

/// A volume of two folders in `from`, for the failure tests below:
/// `(volume id, [folder ids], from, to)`.
async fn two_folder_volume(
    request: &axa_test::TestServer,
    tag: &str,
) -> (
    String,
    [uuid::Uuid; 2],
    case_folder_service_with_rust::main_place_service::Place,
    case_folder_service_with_rust::main_place_service::Place,
) {
    let from = super::seed_location_chain(&format!("Cabinet {tag}-from"));
    let to = super::seed_location_chain(&format!("Cabinet {tag}-to"));
    let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
    let f1 = super::seed_folder(&alice, "General", Some(&from));
    let f2 = super::seed_folder(&alice, "Maternity", Some(&from));
    let created = request
        .post("/api/volumes")
        .json(&serde_json::json!({
            "nhs_number": "943 476 5919", "title": "Alice — Vol 1", "cabinet_id": from.id.to_string(),
        }))
        .await;
    assert_eq!(created.status_code(), 201);
    let id = created.json::<serde_json::Value>()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for f in [&f1, &f2] {
        let r = request
            .post(&format!("/api/volumes/{id}/folders"))
            .json(&serde_json::json!({ "folder_id": f.id.to_string() }))
            .await;
        assert_eq!(r.status_code(), 200);
    }
    (id, [f1.id, f2.id], from, to)
}

/// The volume's own cabinet, read from the Thing stub.
async fn volume_cabinet(id: &str) -> Option<uuid::Uuid> {
    use case_folder_service_with_rust::main_thing_service::Client as _;
    super::main_thing_service()
        .find_volume_by_id(id.parse().unwrap())
        .await
        .unwrap()
        .unwrap()
        .cabinet_id
}

/// Pins: when the Main Thing Service cannot list the volume's folders,
/// the move is a `503` before anything is written. It used to read the
/// failure as "no folders", move none, repoint the volume anyway and
/// answer `200`.
#[tokio::test]
#[serial]
async fn move_volume_refuses_when_its_folders_cannot_be_listed() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, from, to) = two_folder_volume(&request, "VL").await;
        let events_before = super::main_event_service().snapshot().len();

        super::main_thing_service().set_listing_fails(true);
        let moved = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&serde_json::json!({ "to_cabinet_id": to.id.to_string() }))
            .await;
        super::main_thing_service().set_listing_fails(false);

        assert_eq!(moved.status_code(), 503);
        assert_eq!(super::main_event_service().snapshot().len(), events_before);
        assert_eq!(
            volume_cabinet(&id).await,
            Some(from.id),
            "volume not repointed"
        );
        let stored = super::main_thing_service().snapshot();
        for fid in folders {
            let f = stored.iter().find(|f| f.id == fid).unwrap();
            assert_eq!(f.cabinet_id, Some(from.id), "folder not moved");
        }
    })
    .await;
}

/// Pins: a folder moves only once its move event is recorded. When the
/// Main Event Service fails part-way, the walk stops: the folder before
/// the failure has moved with its event, the one after has not moved at
/// all, the volume stays where it was, and the `503` says how far it got.
/// Repeating the request finishes the move.
#[tokio::test]
#[serial]
async fn move_volume_never_moves_a_folder_without_its_event() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, from, to) = two_folder_volume(&request, "VE").await;

        super::main_event_service().fail_records_after(Some(1));
        let moved = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&serde_json::json!({ "to_cabinet_id": to.id.to_string() }))
            .await;
        super::main_event_service().fail_records_after(None);

        assert_eq!(moved.status_code(), 503);
        let message = moved.json::<serde_json::Value>()["error"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(message.contains("1 of 2"), "{message}");

        let events = super::main_event_service().snapshot();
        let stored = super::main_thing_service().snapshot();
        let mut moved_count = 0;
        for fid in folders {
            let f = stored.iter().find(|f| f.id == fid).unwrap();
            let has_event = events
                .iter()
                .any(|e| e.folder_id == fid && e.to_cabinet_id == Some(to.id));
            if f.cabinet_id == Some(to.id) {
                moved_count += 1;
                assert!(has_event, "{fid} moved without a move event");
            } else {
                assert_eq!(f.cabinet_id, Some(from.id));
                assert!(!has_event, "{fid} has an event but did not move");
            }
        }
        assert_eq!(moved_count, 1);
        assert_eq!(
            volume_cabinet(&id).await,
            Some(from.id),
            "volume not repointed"
        );

        let retried = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&serde_json::json!({ "to_cabinet_id": to.id.to_string() }))
            .await;
        assert_eq!(retried.status_code(), 200);
        let stored = super::main_thing_service().snapshot();
        for fid in folders {
            let f = stored.iter().find(|f| f.id == fid).unwrap();
            assert_eq!(f.cabinet_id, Some(to.id));
        }
        assert_eq!(volume_cabinet(&id).await, Some(to.id));
    })
    .await;
}

/// Pins: `GET /api/volumes/{id}` for an unknown id returns `404`.
#[tokio::test]
#[serial]
async fn show_unknown_volume_returns_404() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let response = request
            .get("/api/volumes/00000000-0000-0000-0000-000000000000")
            .await;
        assert_eq!(response.status_code(), 404);
    })
    .await;
}

/// Pins: `GET /api/volumes` lists every volume, and filters by NHS Number
/// (in any spacing) and by a case-insensitive term over the title and the
/// patient's name; a volume with no cabinet reads "In transit".
#[tokio::test]
#[serial]
async fn list_volumes_filters_by_nhs_number_and_term() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cab = super::seed_location_chain("Cabinet L1");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        super::seed_patient_in_main_patient_service("401 023 2137", "Bryn Evans");
        for (nhs, title, cabinet) in [
            (
                "943 476 5919",
                "Alice Johnson — Vol 1",
                Some(cab.id.to_string()),
            ),
            ("401 023 2137", "Bryn Evans — Vol 1", None),
        ] {
            let mut body = serde_json::json!({ "nhs_number": nhs, "title": title });
            if let Some(c) = cabinet {
                body["cabinet_id"] = serde_json::json!(c);
            }
            let r = request.post("/api/volumes").json(&body).await;
            assert_eq!(r.status_code(), 201, "{}", r.text());
        }
        let titles = |v: serde_json::Value| -> Vec<String> {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["title"].as_str().unwrap().to_string())
                .collect()
        };

        let all: serde_json::Value = request.get("/api/volumes").await.json();
        assert_eq!(titles(all.clone()).len(), 2, "{all}");
        let bryn = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Bryn Evans — Vol 1")
            .unwrap();
        assert_eq!(bryn["cabinet_label"], "In transit", "{bryn}");

        let by_nhs: serde_json::Value = request
            .get("/api/volumes?nhs_number=9434765919")
            .await
            .json();
        assert_eq!(titles(by_nhs), vec!["Alice Johnson — Vol 1"]);
        let by_title: serde_json::Value = request.get("/api/volumes?q=BRYN").await.json();
        assert_eq!(titles(by_title.clone()), vec!["Bryn Evans — Vol 1"]);
        assert_eq!(by_title["query"], "BRYN");
        let none: serde_json::Value = request.get("/api/volumes?q=nobody").await.json();
        assert!(titles(none).is_empty());
    })
    .await;
}

/// Pins: a volume move stops, with a `503`, at a folder whose cabinet
/// cannot be updated; the volume is not repointed (AUD-G5).
#[tokio::test]
#[serial]
async fn move_volume_stops_when_a_folder_cannot_be_updated() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, from, to) = two_folder_volume(&request, "VU").await;
        let body = serde_json::json!({ "to_cabinet_id": to.id.to_string() });

        super::main_thing_service().set_cabinet_update_fails(true);
        let failed = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&body)
            .await;
        super::main_thing_service().set_cabinet_update_fails(false);

        assert_eq!(failed.status_code(), 503);
        let message = failed.json::<serde_json::Value>()["error"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(message.contains("0 of 2"), "{message}");
        assert_eq!(volume_cabinet(&id).await, Some(from.id));

        let retried = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&body)
            .await;
        assert_eq!(retried.status_code(), 200);
        let stored = super::main_thing_service().snapshot();
        for fid in folders {
            let f = stored.iter().find(|f| f.id == fid).unwrap();
            assert_eq!(f.cabinet_id, Some(to.id));
        }
    })
    .await;
}

/// Pins: the volume's own pointer failing is a `503` too, not a `200`
/// showing the volume where it was.
#[tokio::test]
#[serial]
async fn move_volume_is_not_reported_done_when_the_volume_cannot_be_updated() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, _folders, _from, to) = two_folder_volume(&request, "VP").await;
        let body = serde_json::json!({ "to_cabinet_id": to.id.to_string() });

        super::main_thing_service().set_volume_update_fails(true);
        let failed = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&body)
            .await;
        super::main_thing_service().set_volume_update_fails(false);

        assert_eq!(failed.status_code(), 503);
        let retried = request
            .post(&format!("/api/volumes/{id}/move"))
            .json(&body)
            .await;
        assert_eq!(retried.status_code(), 200);
        assert_eq!(volume_cabinet(&id).await, Some(to.id));
    })
    .await;
}

/// Pins (D-8): moving a volume to a cabinet that cannot be looked up is a
/// `503`, and to one that does not exist a `422`, with nothing written. Both
/// used to answer `200` and mark every folder "In transit".
#[tokio::test]
#[serial]
async fn move_volume_is_refused_when_its_cabinet_cannot_be_resolved() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, from, to) = two_folder_volume(&request, "VR").await;
        let uri = format!("/api/volumes/{id}/move");
        let body = |cabinet: uuid::Uuid| serde_json::json!({ "to_cabinet_id": cabinet });

        super::main_place_service().set_lookup_fails(true);
        let down = request.post(&uri).json(&body(to.id)).await;
        super::main_place_service().set_lookup_fails(false);
        assert_eq!(down.status_code(), 503, "{}", down.text());

        let unknown = request.post(&uri).json(&body(uuid::Uuid::new_v4())).await;
        assert_eq!(unknown.status_code(), 422, "{}", unknown.text());
        assert!(unknown.json::<serde_json::Value>()["errors"]["to_cabinet_id"].is_string());

        assert!(super::main_event_service().snapshot().is_empty());
        assert_eq!(volume_cabinet(&id).await, Some(from.id));
        let stored = super::main_thing_service().snapshot();
        for fid in folders {
            let f = stored.iter().find(|f| f.id == fid).unwrap();
            assert_eq!(f.cabinet_id, Some(from.id), "folder not moved");
        }
    })
    .await;
}

/// Pins (D-8): a volume is not created "In transit" because its starting
/// cabinet could not be looked up (`503`) or does not exist (`422`).
#[tokio::test]
#[serial]
async fn create_volume_is_refused_when_its_cabinet_cannot_be_resolved() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet VC");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let body = |cabinet: &str| {
            serde_json::json!({
                "nhs_number": "943 476 5919", "title": "Alice — Vol 1", "cabinet_id": cabinet,
            })
        };
        let known = cabinet.id.to_string();

        super::main_place_service().set_lookup_fails(true);
        let down = request.post("/api/volumes").json(&body(&known)).await;
        super::main_place_service().set_lookup_fails(false);
        assert_eq!(down.status_code(), 503, "{}", down.text());

        for bad in [uuid::Uuid::new_v4().to_string(), "cabinet 7".to_string()] {
            let r = request.post("/api/volumes").json(&body(&bad)).await;
            assert_eq!(r.status_code(), 422, "{bad}: {}", r.text());
            assert!(r.json::<serde_json::Value>()["errors"]["cabinet_id"].is_string());
        }

        let listed = request.get("/api/volumes").await;
        let listed: serde_json::Value = listed.json();
        assert!(listed["items"].as_array().unwrap().is_empty());

        let created = request.post("/api/volumes").json(&body(&known)).await;
        assert_eq!(created.status_code(), 201, "{}", created.text());
    })
    .await;
}

/// Pins (AC-AR3d): a volume the Main Thing Service cannot create is a `503`,
/// not a `422` blaming the title; a title already taken is still a `422`.
#[tokio::test]
#[serial]
async fn create_volume_reports_a_thing_service_failure_as_503() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let body = serde_json::json!({ "nhs_number": "943 476 5919", "title": "Vol 1" });

        super::main_thing_service().set_create_fails(true);
        let down = request.post("/api/volumes").json(&body).await;
        super::main_thing_service().set_create_fails(false);
        assert_eq!(down.status_code(), 503, "{}", down.text());

        let created = request.post("/api/volumes").json(&body).await;
        assert_eq!(created.status_code(), 201, "{}", created.text());
        let taken = request.post("/api/volumes").json(&body).await;
        assert_eq!(taken.status_code(), 422, "{}", taken.text());
        assert!(taken.json::<serde_json::Value>()["errors"]["title"].is_string());
    })
    .await;
}

/// Pins (AC-AR3d): renaming a volume that does not exist is a `404`; a
/// lookup or a write the Main Thing Service fails is a `503`. Every one of
/// them used to be a `404`.
#[tokio::test]
#[serial]
async fn rename_tells_an_outage_from_a_missing_volume() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, _folders, _from, _to) = two_folder_volume(&request, "RN").await;
        let uri = format!("/api/volumes/{id}");
        let body = serde_json::json!({ "title": "Renamed Vol" });

        super::main_thing_service().set_volume_lookup_fails(true);
        let lookup = request.patch(&uri).json(&body).await;
        super::main_thing_service().set_volume_lookup_fails(false);
        assert_eq!(lookup.status_code(), 503, "{}", lookup.text());

        super::main_thing_service().set_volume_update_fails(true);
        let write = request.patch(&uri).json(&body).await;
        super::main_thing_service().set_volume_update_fails(false);
        assert_eq!(write.status_code(), 503, "{}", write.text());

        let missing = request
            .patch(&format!("/api/volumes/{}", uuid::Uuid::new_v4()))
            .json(&body)
            .await;
        assert_eq!(missing.status_code(), 404, "{}", missing.text());
    })
    .await;
}

/// Pins (AC-AR3d): a folder that could not be taken out of its volume is a
/// `503`, not a `200`, and repeating the request takes it out.
#[tokio::test]
#[serial]
async fn remove_folder_is_not_reported_done_when_the_write_fails() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, _from, _to) = two_folder_volume(&request, "RF").await;
        let uri = format!("/api/volumes/{id}/folders/{}", folders[0]);

        super::main_thing_service().set_membership_update_fails(true);
        let failed = request.delete(&uri).await;
        super::main_thing_service().set_membership_update_fails(false);
        assert_eq!(failed.status_code(), 503, "{}", failed.text());

        let removed = request.delete(&uri).await;
        assert_eq!(removed.status_code(), 200, "{}", removed.text());
        let body: serde_json::Value = removed.json();
        assert_eq!(body["folder_count"], 1);
    })
    .await;
}

/// Pins (AC-AR2c): a volume move naming a worker who cannot be looked up is
/// a `503`, and one who does not exist a `422`, with nothing written.
#[tokio::test]
#[serial]
async fn move_volume_is_refused_when_its_worker_cannot_be_resolved() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let (id, folders, from, to) = two_folder_volume(&request, "VW").await;
        let nurse = super::seed_worker_in_main_worker_service("Alice Johnson", Some("nurse"));
        let uri = format!("/api/volumes/{id}/move");
        let body = |worker: &str| {
            serde_json::json!({
                "to_cabinet_id": to.id, "worker_id": worker, "moved_by": "Joe Porter",
            })
        };
        let known = nurse.id.to_string();

        super::main_worker_service().set_lookup_fails(true);
        let down = request.post(&uri).json(&body(&known)).await;
        super::main_worker_service().set_lookup_fails(false);
        assert_eq!(down.status_code(), 503, "{}", down.text());

        for bad in [uuid::Uuid::new_v4().to_string(), "nurse 7".to_string()] {
            let r = request.post(&uri).json(&body(&bad)).await;
            assert_eq!(r.status_code(), 422, "{bad}: {}", r.text());
            assert!(r.json::<serde_json::Value>()["errors"]["worker_id"].is_string());
        }

        assert!(super::main_event_service().snapshot().is_empty());
        assert_eq!(volume_cabinet(&id).await, Some(from.id));

        let moved = request.post(&uri).json(&body(&known)).await;
        assert_eq!(moved.status_code(), 200, "{}", moved.text());
        let events = super::main_event_service().snapshot();
        assert_eq!(events.len(), folders.len());
        for event in events {
            assert_eq!(event.worker_id, Some(nurse.id));
            assert_eq!(event.moved_by, "Alice Johnson");
        }
    })
    .await;
}
