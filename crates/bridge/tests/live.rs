// SPDX-License-Identifier: GPL-3.0-only

//! Run by `Tests/Integration/dsh-live.mjs` against an isolated DSH host with a synthetic
//! provider. It inherits `OPENSKYDIVE_DIR` from that script.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use openskydive_bridge::Bridge;
use openskydive_engine::{Access, Command, Engine, Keys, Phase, Shell, View};
use openskydive_platform::Point;
use openskydive_platform::fake::Fake;
use tokio::time::sleep;

struct Headless;

impl Shell for Headless {
    fn render(&self, _view: &View) {}
    fn reveal(&self) {}
    fn annotate(&self, _point: Point, _label: &str) {}
    fn clear_annotation(&self) {}
    fn restore_draft(&self, _text: &str) {}
    fn send_draft(&self) {}
    fn copy(&self, _text: &str) {}
}

async fn wait_for(engine: &Engine, ready: impl Fn(&View) -> bool) -> View {
    for _ in 0..200 {
        let view = engine.view().await.unwrap();
        if ready(&view) {
            return view;
        }
        sleep(Duration::from_millis(60)).await;
    }
    panic!("the engine did not reach the expected state");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the isolated DSH host started by Tests/Integration/dsh-live.mjs"]
async fn isolated_host_session_round_trips_and_accepts_cancel() {
    let bridge = Arc::new(Bridge::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Integrations"),
    ));
    let keys = Keys {
        pick: "P".into(),
        voice: "R".into(),
    };
    let engine = Engine::start(
        Arc::new(Fake::default()).platform(),
        bridge.clone(),
        bridge,
        Arc::new(Headless),
        keys,
    );

    let sessions = engine.sessions().await.unwrap();
    assert_eq!(sessions.len(), 2);
    let first = sessions[0].clone();
    engine
        .connect(Access::Live {
            host: first.host,
            session_id: first.session_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(engine.view().await.unwrap().session_id, first.session_id);

    assert!(engine.submit("native-roundtrip".into()).await);
    let done = wait_for(&engine, |view| !matches!(view.phase, Phase::Running { .. })).await;
    assert_eq!(
        done.phase,
        Phase::Completed {
            reply: "offline reply".into()
        }
    );

    assert!(engine.submit("native-stop".into()).await);
    sleep(Duration::from_millis(360)).await;
    engine.command(Command::Stop);
    let stopped = wait_for(&engine, |view| view.phase == Phase::Stopped && !view.busy).await;
    assert!(stopped.status.contains("接受取消"), "{}", stopped.status);
    engine.command(Command::Shutdown);
}
