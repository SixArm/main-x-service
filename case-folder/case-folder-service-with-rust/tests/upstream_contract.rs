//! Live upstream integration tests exercising `main_thing_service::http::HttpClient`
//! and `main_event_service::http::HttpClient` against running `thing-service-with-axum`
//! and `event-service-with-axum` servers (`CF-X1`).
//!
//! `#[ignore]`d — run with `THING_SERVICE_URL=http://127.0.0.1:15151
//! EVENT_SERVICE_URL=http://127.0.0.1:15152 cargo test --test upstream_contract -- --ignored`.

use case_folder_service_with_rust::main_event_service::Client as EventClient;
use case_folder_service_with_rust::main_event_service::RecordMove;
use case_folder_service_with_rust::main_event_service::http::HttpClient as EventHttpClient;
use case_folder_service_with_rust::main_thing_service::Client as ThingClient;
use case_folder_service_with_rust::main_thing_service::http::HttpClient as ThingHttpClient;
use case_folder_service_with_rust::main_thing_service::{NewFolder, NewVolume};
use uuid::Uuid;

fn letters() -> String {
    Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(10)
        .map(|c| char::from(b'a' + u8::try_from(c.to_digit(16).unwrap()).unwrap()))
        .collect()
}

#[tokio::test]
#[ignore = "requires running thing-service and event-service via THING_SERVICE_URL / EVENT_SERVICE_URL"]
async fn live_thing_and_event_services_round_trip_cf_x1_contract() {
    let thing_url =
        std::env::var("THING_SERVICE_URL").expect("THING_SERVICE_URL must be set for CF-X1 test");
    let event_url =
        std::env::var("EVENT_SERVICE_URL").expect("EVENT_SERVICE_URL must be set for CF-X1 test");

    let thing_client = ThingHttpClient::new(thing_url);
    let event_client = EventHttpClient::new(event_url);

    let tag = letters();
    let patient_id = Uuid::new_v4();
    let nhs = format!(
        "9{}{}",
        Uuid::new_v4().simple().to_string()[..5]
            .chars()
            .map(|c| char::from(b'0' + (c as u8 % 9)))
            .collect::<String>(),
        "1234"
    );
    let cab_a = Uuid::new_v4();
    let cab_b = Uuid::new_v4();
    let cab_c = Uuid::new_v4();

    // 1. Create a volume and two folders for the same patient.
    let vol = thing_client
        .create_volume(NewVolume {
            patient_id,
            nhs_number_snapshot: nhs.clone(),
            patient_name_snapshot: "Gareth Pritchard".to_string(),
            title: format!("VolA{tag}"),
            cabinet_id: Some(cab_a),
            cabinet_path_snapshot: Some("Room 1 - Cab A".to_string()),
        })
        .await
        .expect("create_volume succeeds against live thing-service");
    assert_eq!(vol.cabinet_id, Some(cab_a));

    let folder1 = thing_client
        .create(NewFolder {
            patient_id,
            nhs_number_snapshot: nhs.clone(),
            patient_name_snapshot: "Gareth Pritchard".to_string(),
            title: format!("Cardio{tag}"),
            cabinet_id: Some(cab_a),
            cabinet_path_snapshot: Some("Room 1 - Cab A".to_string()),
            notes: Some("Primary outpatient bundle".to_string()),
            volume_id: Some(vol.id),
            volume_title_snapshot: Some(vol.title.clone()),
        })
        .await
        .expect("create first folder");
    assert_eq!(folder1.patient_id, patient_id);
    assert_eq!(folder1.cabinet_id, Some(cab_a));
    assert_eq!(folder1.volume_id, Some(vol.id));

    let folder2 = thing_client
        .create(NewFolder {
            patient_id,
            nhs_number_snapshot: nhs.clone(),
            patient_name_snapshot: "Gareth Pritchard".to_string(),
            title: format!("Neurology{tag}"),
            cabinet_id: Some(cab_a),
            cabinet_path_snapshot: Some("Room 1 - Cab A".to_string()),
            notes: None,
            volume_id: None,
            volume_title_snapshot: None,
        })
        .await
        .expect("create second folder for same patient without duplicate collision");

    // 2. Updates via GET+PUT preserve patient/NHS/notes metadata.
    let moved_f1 = thing_client
        .update_cabinet(folder1.id, Some(cab_b), Some("Room 2 - Cab B".to_string()))
        .await
        .expect("update_cabinet succeeds via GET+PUT");
    assert_eq!(moved_f1.cabinet_id, Some(cab_b));
    assert_eq!(
        moved_f1.cabinet_path_snapshot.as_deref(),
        Some("Room 2 - Cab B")
    );
    assert_eq!(moved_f1.patient_id, patient_id);
    assert_eq!(moved_f1.volume_id, Some(vol.id));

    let moved_vol = thing_client
        .update_volume_cabinet(vol.id, Some(cab_b), Some("Room 2 - Cab B".to_string()))
        .await
        .expect("update_volume_cabinet succeeds");
    assert_eq!(moved_vol.cabinet_id, Some(cab_b));

    let renamed_vol = thing_client
        .rename_volume(vol.id, format!("VolB{tag}"))
        .await
        .expect("rename_volume succeeds");
    assert_eq!(renamed_vol.title, format!("VolB{tag}"));

    let re_bundled = thing_client
        .set_folder_volume(folder2.id, Some(vol.id), Some(renamed_vol.title.clone()))
        .await
        .expect("set_folder_volume succeeds");
    assert_eq!(re_bundled.volume_id, Some(vol.id));
    assert_eq!(re_bundled.patient_id, patient_id);

    // 3. Reads: find_by_id, find_volume_by_id, search (both non-empty & empty), list_for_patient, list_for_nhs_number, list_volumes.
    assert!(thing_client.find_by_id(folder1.id).await.unwrap().is_some());
    assert!(
        thing_client
            .find_volume_by_id(vol.id)
            .await
            .unwrap()
            .is_some()
    );

    let searched = thing_client.search(&format!("Cardio{tag}")).await.unwrap();
    assert!(searched.iter().any(|f| f.id == folder1.id), "{searched:?}");

    let enumerated = thing_client.search("").await.unwrap();
    assert!(enumerated.iter().any(|f| f.id == folder1.id));
    assert!(enumerated.iter().any(|f| f.id == folder2.id));

    let by_patient = thing_client.list_for_patient(patient_id).await.unwrap();
    assert_eq!(by_patient.len(), 2, "{by_patient:?}");

    let by_nhs = thing_client.list_for_nhs_number(&nhs).await.unwrap();
    assert_eq!(by_nhs.len(), 2, "{by_nhs:?}");

    let vols = thing_client.list_volumes().await.unwrap();
    assert!(vols.iter().any(|v| v.id == vol.id));

    // 4. Event service: record two same-day moves for the same folder without 409 collision.
    let worker_id = Uuid::new_v4();
    let m1 = event_client
        .record(RecordMove {
            folder_id: folder1.id,
            patient_id,
            nhs_number: nhs.clone(),
            patient_name: "Gareth Pritchard".to_string(),
            folder_title: folder1.title.clone(),
            from_cabinet_id: Some(cab_a),
            to_cabinet_id: Some(cab_b),
            from_cabinet_label: "Room 1 - Cab A".to_string(),
            to_cabinet_label: "Room 2 - Cab B".to_string(),
            worker_id: Some(worker_id),
            moved_by: "Sam Porter".to_string(),
            worker_role_snapshot: Some("porter".to_string()),
            reason: Some("Clinic transfer".to_string()),
        })
        .await
        .expect("record first move succeeds against live event-service");
    assert_eq!(m1.folder_id, folder1.id);

    let m2 = event_client
        .record(RecordMove {
            folder_id: folder1.id,
            patient_id,
            nhs_number: nhs.clone(),
            patient_name: "Gareth Pritchard".to_string(),
            folder_title: folder1.title.clone(),
            from_cabinet_id: Some(cab_b),
            to_cabinet_id: Some(cab_c),
            from_cabinet_label: "Room 2 - Cab B".to_string(),
            to_cabinet_label: "Room 3 - Cab C".to_string(),
            worker_id: Some(worker_id),
            moved_by: "Sam Porter".to_string(),
            worker_role_snapshot: Some("porter".to_string()),
            reason: Some("Follow-up clinic".to_string()),
        })
        .await
        .expect("second move of same folder on same day must not collide with 409");
    assert_ne!(m1.id, m2.id);

    let folder_moves = event_client.list_for_folder(folder1.id).await.unwrap();
    assert_eq!(folder_moves.moves.len(), 2, "{folder_moves:?}");

    let patient_moves = event_client.list_for_patient(patient_id).await.unwrap();
    assert_eq!(patient_moves.moves.len(), 2, "{patient_moves:?}");

    let recent_moves = event_client.list_recent(10).await.unwrap();
    assert!(recent_moves.iter().any(|m| m.id == m1.id));

    let all_moves = event_client.list_all().await.unwrap();
    assert!(all_moves.moves.iter().any(|m| m.id == m2.id));
}
