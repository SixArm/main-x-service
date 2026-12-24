use axa_test::prelude::*;
use case_folder_service_with_rust::app::App;
use serial_test::serial;

#[tokio::test]
#[serial]
async fn list_filters_by_query() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F1");
        let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let bob = super::seed_patient_in_main_patient_service("987 654 3210", "Bob Smith");
        super::seed_folder(&alice, "Volume 1", Some(&cabinet));
        super::seed_folder(&alice, "Maternity", Some(&cabinet));
        super::seed_folder(&bob, "General", Some(&cabinet));

        let full = request.get("/api/folders").await;
        assert_eq!(full.status_code(), 200);
        let body: serde_json::Value = full.json();
        let titles: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles.len(), 3);
        assert!(titles.contains(&"Volume 1"));
        assert!(titles.contains(&"Maternity"));
        assert!(titles.contains(&"General"));

        let filtered = request.get("/api/folders?q=Maternity").await;
        assert_eq!(filtered.status_code(), 200);
        let body: serde_json::Value = filtered.json();
        let titles: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["Maternity"]);
        assert_eq!(body["query"], "Maternity");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn list_filters_by_nhs_number() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F1b");
        let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let bob = super::seed_patient_in_main_patient_service("987 654 3210", "Bob Smith");
        super::seed_folder(&alice, "Volume 1", Some(&cabinet));
        super::seed_folder(&bob, "General", Some(&cabinet));

        let response = request
            .get("/api/folders?nhs_number=943%20476%205919")
            .await;
        assert_eq!(response.status_code(), 200);
        let body: serde_json::Value = response.json();
        let titles: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["Volume 1"]);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn create_folder_creates_patient_via_main_patient_service_and_returns_201() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F2");

        let response = request
            .post("/api/folders")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919",
                "patient_name": "Alice Johnson",
                "date_of_birth": "1991-04-12",
                "title": "Volume 1",
                "cabinet_id": cabinet.id.to_string(),
                "notes": null,
            }))
            .await;
        assert_eq!(response.status_code(), 201);
        let location = response
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(location.starts_with("/api/folders/"));

        let body: serde_json::Value = response.json();
        assert_eq!(body["title"], "Volume 1");
        assert_eq!(body["status"], "in-cabinet");

        let state = super::main_patient_service().snapshot();
        assert!(state.iter().any(|p| p.name == "Alice Johnson"));
        let folders = super::main_thing_service().snapshot();
        assert!(folders.iter().any(|f| f.title == "Volume 1"));
        let events = super::main_event_service().snapshot();
        assert!(events.iter().any(|e| e.folder_title == "Volume 1"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn create_folder_attaches_to_existing_main_patient_service_patient() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F3");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");

        let response = request
            .post("/api/folders")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919",
                "title": "Cardiology 2023",
                "cabinet_id": cabinet.id.to_string(),
            }))
            .await;
        assert_eq!(response.status_code(), 201);
        let body: serde_json::Value = response.json();
        assert_eq!(body["title"], "Cardiology 2023");
        assert_eq!(body["patient_name"], "Alice Johnson");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn create_folder_with_invalid_nhs_returns_422() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let response = request
            .post("/api/folders")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5918",
                "patient_name": "Invalid Patient",
                "date_of_birth": "1990-01-01",
                "title": "General",
            }))
            .await;
        assert_eq!(response.status_code(), 422);
        let body: serde_json::Value = response.json();
        assert!(
            body["errors"]["nhs_number"]
                .as_str()
                .unwrap()
                .contains("Modulus 11")
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn show_unknown_folder_returns_404() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let response = request
            .get("/api/folders/00000000-0000-0000-0000-000000000000")
            .await;
        assert_eq!(response.status_code(), 404);
        let body: serde_json::Value = response.json();
        assert_eq!(body["error"], "Folder not found");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn folder_history_lists_events_for_folder() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F4");
        let alice = super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let folder = super::seed_folder(&alice, "Volume 1", Some(&cabinet));

        // Empty history is still a 200 with an empty items array.
        let response = request
            .get(&format!("/api/folders/{}/history", folder.id))
            .await;
        assert_eq!(response.status_code(), 200);
        let body: serde_json::Value = response.json();
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    })
    .await;
}

/// Pins: a folder needs a title (checked first, on its own), and
/// registering a new patient needs a name and a date of birth, each its
/// own `422` error.
#[tokio::test]
#[serial]
async fn create_folder_names_each_missing_field() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let r = request
            .post("/api/folders")
            .json(&serde_json::json!({ "nhs_number": "943 476 5919", "title": " " }))
            .await;
        assert_eq!(r.status_code(), 422, "{}", r.text());
        assert!(r.json::<serde_json::Value>()["errors"]["title"].is_string());

        let r = request
            .post("/api/folders")
            .json(&serde_json::json!({ "nhs_number": "943 476 5919", "title": "Volume 1" }))
            .await;
        assert_eq!(r.status_code(), 422, "{}", r.text());
        let errors = &r.json::<serde_json::Value>()["errors"];
        for field in ["patient_name", "date_of_birth"] {
            assert!(errors[field].is_string(), "{field}: {errors}");
        }
    })
    .await;
}

/// Pins: a folder joins a volume only of its own patient. The same
/// patient's volume is attached and its title snapshotted; another
/// patient's volume is a `422`; an unknown volume id is ignored.
#[tokio::test]
#[serial]
async fn create_folder_joins_only_its_own_patients_volume() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F9");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        super::seed_patient_in_main_patient_service("401 023 2137", "Bryn Evans");
        let volume =
            |nhs: &str, title: &str| serde_json::json!({ "nhs_number": nhs, "title": title });
        let alice_vol: serde_json::Value = request
            .post("/api/volumes")
            .json(&volume("943 476 5919", "Alice — Vol 1"))
            .await
            .json();
        let bryn_vol: serde_json::Value = request
            .post("/api/volumes")
            .json(&volume("401 023 2137", "Bryn — Vol 1"))
            .await
            .json();
        let folder = |title: &str, vol: &serde_json::Value| {
            serde_json::json!({
                "nhs_number": "943 476 5919", "title": title,
                "cabinet_id": cabinet.id.to_string(), "volume_id": vol,
            })
        };

        let own = request
            .post("/api/folders")
            .json(&folder("Own", &alice_vol["id"]))
            .await;
        assert_eq!(own.status_code(), 201, "{}", own.text());
        assert_eq!(
            own.json::<serde_json::Value>()["volume_id"],
            alice_vol["id"]
        );

        let other = request
            .post("/api/folders")
            .json(&folder("Other", &bryn_vol["id"]))
            .await;
        assert_eq!(other.status_code(), 422, "{}", other.text());
        assert!(other.json::<serde_json::Value>()["errors"]["volume_id"].is_string());

        let unknown = serde_json::json!(uuid::Uuid::new_v4().to_string());
        let loose = request
            .post("/api/folders")
            .json(&folder("Loose", &unknown))
            .await;
        assert_eq!(loose.status_code(), 201, "{}", loose.text());
        assert!(loose.json::<serde_json::Value>()["volume_id"].is_null());
    })
    .await;
}

/// Pins (AC-AR3a, AUD-G12): a folder whose "Folder created" event cannot
/// be recorded is not reported as a success. The `503` names the folder
/// and says how to record the event, and doing that works.
#[tokio::test]
#[serial]
async fn create_folder_without_its_audit_event_is_not_a_success() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F10");
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        super::main_event_service().fail_records_after(Some(0));

        let response = request
            .post("/api/folders")
            .json(&serde_json::json!({
                "nhs_number": "943 476 5919",
                "title": "Volume 1",
                "cabinet_id": cabinet.id.to_string(),
            }))
            .await;
        assert_eq!(response.status_code(), 503, "{}", response.text());
        let folders = super::main_thing_service().snapshot();
        let [folder] = folders.as_slice() else {
            panic!("one folder, got {}", folders.len());
        };
        let error = response.json::<serde_json::Value>()["error"].to_string();
        for part in [
            &folder.id.to_string(),
            "do not create it again",
            "POST /api/moves",
        ] {
            assert!(error.contains(part), "{part}: {error}");
        }

        super::main_event_service().fail_records_after(None);
        let repair = request
            .post("/api/moves")
            .json(&serde_json::json!({
                "folder_id": folder.id.to_string(),
                "to_cabinet_id": cabinet.id.to_string(),
                "reason": "Folder created",
            }))
            .await;
        assert_eq!(repair.status_code(), 201, "{}", repair.text());
        assert_eq!(super::main_event_service().snapshot().len(), 1);
    })
    .await;
}

/// Pins (AC-AR3b, AUD-G15): when the Main Thing Service cannot look up the
/// requested volume, or cannot create the folder, the answer is `503` and
/// nothing is filed. A title already taken stays a `422`.
#[tokio::test]
#[serial]
async fn create_folder_reports_a_thing_service_failure_as_503() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        super::seed_patient_in_main_patient_service("943 476 5919", "Alice Johnson");
        let mut body = serde_json::json!({
            "nhs_number": "943 476 5919",
            "title": "Volume 1",
            "volume_id": uuid::Uuid::new_v4().to_string(),
        });

        super::main_thing_service().set_volume_lookup_fails(true);
        let r = request.post("/api/folders").json(&body).await;
        assert_eq!(r.status_code(), 503, "volume lookup: {}", r.text());
        assert!(super::main_thing_service().snapshot().is_empty());
        super::main_thing_service().set_volume_lookup_fails(false);

        body["volume_id"] = serde_json::Value::Null;
        super::main_thing_service().set_create_fails(true);
        let r = request.post("/api/folders").json(&body).await;
        assert_eq!(r.status_code(), 503, "create: {}", r.text());
        assert!(super::main_event_service().snapshot().is_empty());
        super::main_thing_service().set_create_fails(false);

        let r = request.post("/api/folders").json(&body).await;
        assert_eq!(r.status_code(), 201, "{}", r.text());
        let r = request.post("/api/folders").json(&body).await;
        assert_eq!(r.status_code(), 422, "duplicate title: {}", r.text());
        assert!(r.json::<serde_json::Value>()["errors"]["title"].is_string());
    })
    .await;
}

/// Pins (D-8, AC-AR3c): a starting cabinet that cannot be looked up is a
/// `503`, and one that does not exist a `422`, before the patient is
/// registered or the folder created. Both used to answer `201` with the
/// folder "In transit".
#[tokio::test]
#[serial]
async fn create_folder_is_refused_when_its_cabinet_cannot_be_resolved() {
    request::<App, _, _>(|request, ctx| async move {
        super::clean_db(&ctx).await;
        let cabinet = super::seed_location_chain("Cabinet F12");
        let body = |cabinet: &str| {
            serde_json::json!({
                "nhs_number": "943 476 5919", "patient_name": "Alice Johnson",
                "date_of_birth": "1980-01-02", "title": "Volume 1",
                "cabinet_id": cabinet,
            })
        };
        let known = cabinet.id.to_string();

        super::main_place_service().set_lookup_fails(true);
        let down = request.post("/api/folders").json(&body(&known)).await;
        super::main_place_service().set_lookup_fails(false);
        assert_eq!(down.status_code(), 503, "{}", down.text());

        for bad in [uuid::Uuid::new_v4().to_string(), "cabinet 7".to_string()] {
            let r = request.post("/api/folders").json(&body(&bad)).await;
            assert_eq!(r.status_code(), 422, "{bad}: {}", r.text());
            assert!(r.json::<serde_json::Value>()["errors"]["cabinet_id"].is_string());
        }

        assert!(super::main_patient_service().snapshot().is_empty());
        assert!(super::main_thing_service().snapshot().is_empty());
        assert!(super::main_event_service().snapshot().is_empty());

        let created = request.post("/api/folders").json(&body(&known)).await;
        assert_eq!(created.status_code(), 201, "{}", created.text());
    })
    .await;
}
