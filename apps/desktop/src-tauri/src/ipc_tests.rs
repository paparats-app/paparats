//! The real IPC path on Tauri's mock runtime: the same `specta_builder()` registry, camelCase
//! argument names as the generated bindings send them, `{ kind, message }` errors, and the typed
//! download events reaching listeners.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use paparats_download::SimulatedTransfer;
use paparats_install::SimulatedInstaller;
use paparats_storage::Storage;
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use crate::events::TauriEvents;
use crate::services::testing::{TODAY, fixed_clock};
use crate::services::{AppState, Strategies};

/// A mock app with the full command/event registry and a fast simulated world (2 ms ticks).
fn app() -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let builder = crate::specta_builder::<MockRuntime>();
    let app = mock_builder()
        .invoke_handler(builder.invoke_handler())
        .build(mock_context(noop_assets()))
        .unwrap();
    builder.mount_events(&app);
    let tick = Duration::from_millis(2);
    let storage = Arc::new(Storage::open_in_memory().unwrap());
    let strategies = Strategies::simulated(
        &storage,
        Arc::new(SimulatedTransfer::with_random(|| 1.0).with_tick(tick)),
        Arc::new(SimulatedInstaller::with_timing(tick, 8)),
    )
    .unwrap();
    let state = AppState::new(
        storage,
        Arc::new(TauriEvents::new(app.handle().clone())),
        tauri::async_runtime::handle().inner().clone(),
        fixed_clock(TODAY),
        strategies,
    )
    .unwrap();
    app.manage(state);
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    (app, webview)
}

fn invoke(webview: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().unwrap())
}

#[test]
fn commands_round_trip_through_ipc() {
    let (_app, w) = app();

    assert_eq!(invoke(&w, "system_today", json!({})).unwrap(), json!(TODAY));
    let catalog = invoke(&w, "catalog_get_catalog", json!({})).unwrap();
    assert_eq!(catalog["apps"].as_array().map(Vec::len), Some(32));

    let lib = invoke(
        &w,
        "install_set_favorite",
        json!({"appId": "krita", "favorite": true}),
    )
    .unwrap();
    assert!(
        lib["favorites"]
            .as_array()
            .unwrap()
            .contains(&json!("krita"))
    );

    let err = invoke(&w, "channels_unsubscribe", json!({"channelId": "paparats"})).unwrap_err();
    assert_eq!(err["kind"], "invalid");
    let err = invoke(&w, "ideas_vote", json!({"ideaId": "ghost"})).unwrap_err();
    assert_eq!(err["kind"], "notFound");

    let found = invoke(
        &w,
        "channels_lookup",
        json!({"address": "https://vitrazh.example/"}),
    )
    .unwrap();
    assert_eq!(found, json!({"kind": "found", "channel": found["channel"]}));
    assert_eq!(found["channel"]["id"], "vitrazh");

    let draft = json!({"kind": "new", "appId": null, "category": "utilities",
                       "title": "Tray timer", "body": "Counts down."});
    let idea = invoke(&w, "ideas_propose", json!({ "draft": draft })).unwrap();
    assert_eq!(idea["id"], "u1");
    assert_eq!(idea["title"], "Tray timer");
    let short = json!({"kind": "new", "appId": null, "category": null, "title": "Hi", "body": ""});
    let err = invoke(&w, "ideas_propose", json!({ "draft": short })).unwrap_err();
    assert_eq!(err["kind"], "invalid");

    let actor = json!({"kind": "developer", "channelId": "kvetka"});
    let idea = invoke(
        &w,
        "ideas_comment",
        json!({"ideaId": "clip", "text": "On it", "actor": actor}),
    )
    .unwrap();
    let last = idea["comments"]
        .as_array()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_eq!(last["dev"], "kvetka");

    let account = invoke(&w, "account_purchase", json!({"plan": "monthly"})).unwrap();
    assert_eq!(account["subscription"]["renewsOn"], "2026-10-15");
    let err = invoke(&w, "account_purchase", json!({"plan": "free"})).unwrap_err();
    assert_eq!(err["kind"], "invalid");

    let sync = invoke(&w, "channels_sync", json!({"channelId": "fossfriends"})).unwrap();
    assert_eq!(sync, json!({"kind": "unreachable", "days": 16}));

    let err = invoke(&w, "downloads_set_concurrency", json!({"limit": 0})).unwrap_err();
    assert_eq!(err["kind"], "invalid");
    invoke(&w, "downloads_set_concurrency", json!({"limit": 4})).unwrap();
    let snapshot = invoke(&w, "downloads_snapshot", json!({})).unwrap();
    assert_eq!(
        snapshot,
        json!({"items": [], "concurrency": 4, "online": true})
    );
}

#[test]
fn concurrency_accepts_any_whole_number_from_one() {
    let (_app, w) = app();
    invoke(&w, "downloads_set_concurrency", json!({"limit": 300})).unwrap();
    let snapshot = invoke(&w, "downloads_snapshot", json!({})).unwrap();
    assert_eq!(snapshot["concurrency"], 255, "saturates at 255");
}

#[test]
fn malformed_arguments_are_rejected_before_the_command_runs() {
    // Tauri rejects arguments that do not deserialize with a plain string, not an `AppError`:
    // the UI adapters (`services/tauri/result.ts`) map such errors to `internal` and validate
    // what the mock validates (e.g. a fractional concurrency) before invoking.
    let (_app, w) = app();
    for args in [json!({"limit": -1}), json!({"limit": 1.5}), json!({})] {
        let err = invoke(&w, "downloads_set_concurrency", args).unwrap_err();
        assert!(err.is_string(), "{err}");
    }
    let snapshot = invoke(&w, "downloads_snapshot", json!({})).unwrap();
    assert_eq!(snapshot["concurrency"], 2, "unchanged");
}

#[test]
fn official_channel_idea_and_account_rules_cross_ipc_as_typed_errors() {
    // The rules the UI tests exercise on the mock (docs/decisions.md D12), end to end.
    let (_app, w) = app();
    let err = invoke(
        &w,
        "channels_set_paused",
        json!({"channelId": "paparats", "paused": true}),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "invalid");
    let err = invoke(
        &w,
        "channels_set_paused",
        json!({"channelId": "vitrazh", "paused": true}),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "notFound", "not followed");
    let err = invoke(&w, "channels_subscribe", json!({"channelId": "ghost"})).unwrap_err();
    assert_eq!(err["kind"], "notFound");

    invoke(
        &w,
        "ideas_take",
        json!({"ideaId": "clip", "channelId": "kvetka"}),
    )
    .unwrap();
    let err = invoke(
        &w,
        "ideas_take",
        json!({"ideaId": "clip", "channelId": "kvetka"}),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "invalid", "only open ideas can be taken");
    let err = invoke(
        &w,
        "ideas_comment",
        json!({"ideaId": "clip", "text": "  ", "actor": {"kind": "user"}}),
    )
    .unwrap_err();
    assert_eq!(err["kind"], "invalid");

    let err = invoke(&w, "account_remove_device", json!({"deviceId": "dev-1"})).unwrap_err();
    assert_eq!(err["kind"], "invalid", "this PC");
    let account = invoke(&w, "account_purchase", json!({"plan": "yearly"})).unwrap();
    assert_eq!(account["subscription"]["renewsOn"], "2027-09-15");
    let account = invoke(&w, "account_cancel_plan", json!({})).unwrap();
    assert_eq!(account["subscription"]["plan"], "free");
    assert_eq!(account["subscription"]["renewsOn"], Value::Null);
}

#[test]
fn download_events_arrive_after_the_library_is_updated() {
    let (app, w) = app();
    let (tx, rx) = mpsc::channel::<(Value, Option<String>)>();
    let handle = app.handle().clone();
    // Runs synchronously inside `emit`: what the library says at the moment `installed` arrives.
    app.listen_any("download://state", move |event| {
        let payload: Value = serde_json::from_str(event.payload()).unwrap();
        let version = handle
            .state::<AppState>()
            .installed_now()
            .unwrap()
            .into_iter()
            .find(|a| a.app_id == "obsidian")
            .map(|a| a.version);
        let _ = tx.send((payload, version));
    });
    let (ptx, prx) = mpsc::channel::<Value>();
    app.listen_any("download://progress", move |event| {
        let _ = ptx.send(serde_json::from_str(event.payload()).unwrap());
    });

    let request =
        json!({"appId": "obsidian", "version": "1.8.10", "sizeMb": 12.0, "kind": "update"});
    invoke(&w, "downloads_enqueue", json!({"requests": [request]})).unwrap();

    let mut phases = Vec::new();
    let installed_version = loop {
        let (payload, version) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("download state event");
        assert_eq!(payload["appId"], "obsidian");
        phases.push(
            payload["phase"]["kind"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        if payload["phase"]["kind"] == "installed" {
            assert_eq!(
                payload["phase"],
                json!({"kind": "installed", "version": "1.8.10", "update": true, "restartRequired": false})
            );
            break version;
        }
    };
    assert_eq!(phases, ["queued", "downloading", "installing", "installed"]);
    assert_eq!(
        installed_version.as_deref(),
        Some("1.8.10"),
        "recorded before the event"
    );

    let progress: Vec<Value> = prx.try_iter().collect();
    assert_eq!(progress.len(), 10);
    assert_eq!(
        progress[0],
        json!({"appId": "obsidian", "progress": 10.0, "receivedMb": 1.2, "sizeMb": 12.0})
    );
    let account = invoke(&w, "account_get", json!({})).unwrap();
    assert_eq!(account["activity"][0]["appId"], "obsidian");
    assert_eq!(account["activity"][0]["kind"], "updated");
}

#[test]
fn shell_commands_cross_ipc() {
    use crate::shell::Shell;
    use crate::shell::testing::{Call, Recorder, start};
    use crate::tray::TrayItem;

    let (app, w) = app();
    let recorder = Recorder::default();
    app.manage(Shell::new(recorder.clone(), &start(false)));
    let shell = app.state::<Shell>();
    shell.open_url(&"paparats://channel/vitrazh".parse().unwrap());
    shell.tray_item(TrayItem::Open);
    recorder.clear();

    invoke(&w, "shell_set_locale", json!({"locale": "ru"})).unwrap();
    invoke(&w, "shell_set_minimize_to_tray", json!({"enabled": false})).unwrap();
    invoke(&w, "shell_window_ready", json!({})).unwrap();
    assert_eq!(
        invoke(&w, "shell_take_deep_links", json!({})).unwrap(),
        json!([{"kind": "channel", "id": "vitrazh"}])
    );
    assert!(!shell.minimize_to_tray());
    assert_eq!(
        recorder.calls(),
        [Call::Relabel("Открыть Paparats"), Call::Reveal]
    );

    let err = invoke(&w, "shell_set_locale", json!({"locale": "de"})).unwrap_err();
    assert!(
        err.is_string(),
        "a malformed argument is Tauri's own error: {err}"
    );
}

#[test]
fn shell_events_reach_listeners() {
    use crate::deep_link::DeepLinkTarget;
    use crate::events::{DeepLinkEvent, TrayActionEvent};
    use crate::tray::TrayAction;
    use tauri_specta::Event;

    let (app, _w) = app();
    let (tx, rx) = mpsc::channel::<String>();
    let links = tx.clone();
    app.listen_any("shell://deep-link", move |e| {
        let _ = links.send(e.payload().to_owned());
    });
    app.listen_any("shell://tray-action", move |e| {
        let _ = tx.send(e.payload().to_owned());
    });
    DeepLinkEvent(DeepLinkTarget::App("obs".into()))
        .emit(app.handle())
        .unwrap();
    TrayActionEvent(TrayAction::CheckForUpdates)
        .emit(app.handle())
        .unwrap();
    let wait = Duration::from_secs(2);
    assert_eq!(
        rx.recv_timeout(wait).unwrap(),
        r#"{"kind":"app","id":"obs"}"#
    );
    assert_eq!(rx.recv_timeout(wait).unwrap(), r#""checkForUpdates""#);
}
