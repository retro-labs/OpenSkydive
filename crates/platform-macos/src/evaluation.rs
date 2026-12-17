// SPDX-License-Identifier: GPL-3.0-only

//! Opt-in evaluation only. Use the real engine, connector, AX targets and JPEG encoder.
//! The desktop is restricted to a disposable AppKit window, the microphone is synthetic.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openskydive_bridge::Bridge;
use openskydive_core::{DesktopAction, Failure};
use openskydive_engine::{Command, Engine, Keys, Provider, RealtimeAccess, Shell, View};
use openskydive_platform::fake::Fake;
use openskydive_platform::{BoxFuture, Frame, Point, Pointer, Rect, Screen, Sound, Target, VoiceGate, WindowTree};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::{capture, pointer::Desktop, tree};

#[derive(Clone, Copy)]
struct Fixture {
    pid: i32,
    window: u32,
    area: Rect,
}

impl Pointer for Fixture {
    fn position(&self) -> Result<Point, Failure> {
        Ok(Point {
            x: self.area.x + self.area.width / 2.,
            y: self.area.y + self.area.height / 2.,
        })
    }
    fn screen(&self) -> Result<Screen, Failure> {
        Ok(Screen { id: 1, area: self.area })
    }
    fn activity(&self) -> Result<u64, Failure> {
        Desktop.activity()
    }
    fn window(&self, at: Point) -> Result<WindowTree, Failure> {
        let mut tree = tree::fixture(self.pid, self.window, at)?;
        tree.controls
            .retain(|node| node.role == "文本" || node.selection && node.actions.contains(&DesktopAction::Click));
        Ok(tree)
    }
    fn sample(&self, _: Option<Point>) -> Result<Box<dyn Target>, Failure> {
        Err("评测禁止坐标取点".into())
    }
    fn wheel(&self, _: i32) -> Result<(), Failure> {
        Err("评测禁止系统滚轮".into())
    }
    fn look(&self, _: u32) -> BoxFuture<'static, Result<Frame, Failure>> {
        let fixture = *self;
        Box::pin(async move {
            let screen = fixture.screen()?;
            let jpeg = capture::fixture(
                fixture.pid,
                fixture.window,
                screen.area.width as usize,
                screen.area.height as usize,
            )
            .await?;
            Ok(Frame { screen, jpeg })
        })
    }
}

struct Panel(mpsc::UnboundedSender<View>);
impl Shell for Panel {
    fn render(&self, view: &View) {
        let _ = self.0.send(view.clone());
    }
    fn reveal(&self) {}
    fn annotate(&self, _: Point, _: &str) {}
    fn clear_annotation(&self) {}
    fn restore_draft(&self, _: &str) {}
    fn send_draft(&self) {}
    fn copy(&self, _: &str) {}
}

// Deliver 20 ms buffers at wall-clock speed through the application's voice detector.
async fn onset(voice: &Fake) {
    let mut gate = VoiceGate::default();
    let samples: Vec<_> = (0..960)
        .map(|i| 0.1 * (i as f32 * 200. * std::f32::consts::TAU / 48_000.).sin())
        .collect();
    for _ in 0..10 {
        sleep(Duration::from_millis(20)).await;
        if gate.feed(&samples, 48_000.) == Some(true) {
            assert!(voice.sound(Sound::Voice(true)) || voice.hear(openskydive_platform::Heard::Voice(true)));
            return;
        }
    }
    panic!("no voice onset");
}

async fn trial(fixture: Fixture, port: u16, case: &Value) -> Value {
    let voice = Arc::new(Fake::default());
    let mut platform = voice.platform();
    platform.pointer = Arc::new(fixture);
    let bridge = Arc::new(Bridge::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Integrations"),
    ));
    let (out, mut views) = mpsc::unbounded_channel();
    let engine = Engine::start(
        platform,
        bridge.clone(),
        bridge,
        Arc::new(Panel(out)),
        Keys {
            pick: "P".into(),
            voice: "R".into(),
        },
    );
    let local = case["task"].is_string();
    let read_only = case["readOnly"] == true;
    engine.command(Command::Realtime(Some(RealtimeAccess {
        provider: if local { Provider::Minicpm } else { Provider::Gemini },
        key: "local-evaluation".into(),
        model: case["id"].as_str().unwrap().into(),
        base_url: format!("http://127.0.0.1:{port}"),
        acts: !read_only,
        share_controls: !read_only,
        share_agent_reply: false,
    })));
    engine.command(Command::ToggleLive);
    let mut answer = None;
    let mut pending_turn = false;
    let mut approvals = 0;
    let mut reviewed = String::new();
    let mut started = None;
    let mut interrupt: Option<Instant> = None;
    let mut cancel_us = None;
    let mut was_live = false;
    let mut last_step = 0;
    let mut native_status = None;
    let mut stats = Default::default();
    let mut paused = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let error = loop {
        let Ok(Some(view)) = tokio::time::timeout_at(deadline, views.recv()).await else {
            break Some("desktop trial timed out".to_owned());
        };
        if was_live && !view.live {
            break Some(view.status);
        }
        was_live |= view.live;
        let Some(desktop) = view.realtime.as_ref().and_then(|r| r.desktop.as_ref()) else {
            continue;
        };
        stats = desktop.stats.clone();
        paused = desktop.paused;
        if stats.failures > 0 || stats.tree_misses > 0 {
            break Some("fixture capture or AX scan failed".into());
        }
        if stats.frames == 0 {
            continue;
        }
        if started.is_none() {
            if desktop.controls
                != (if read_only {
                    0
                } else {
                    case["controls"].as_u64().unwrap_or(6) as usize
                })
            {
                break Some(format!("unexpected AX tree: {} controls", desktop.controls));
            }
            started = Some(Instant::now());
            if local {
                let session = view.realtime.as_ref().unwrap().local_session.unwrap();
                assert!(
                    engine
                        .submit_local(session, case["task"].as_str().unwrap().to_string())
                        .await
                );
            } else {
                assert!(voice.sound(Sound::Samples(vec![0; 1600])));
            }
        }
        if desktop.stats.steps > last_step {
            last_step = desktop.stats.steps;
            native_status = Some(view.status.clone());
        }
        if case["interrupt"] == "active" && interrupt.is_none() && desktop.stats.steps == 1 && desktop.remaining > 0 {
            interrupt = Some(Instant::now());
            engine.command(Command::TakeOver);
        } else if let Some(pending) = view.pending.filter(|step| step.target != reviewed) {
            assert_eq!(pending.action, DesktopAction::Click);
            reviewed = pending.target.clone();
            if interrupt.is_some() {
                break Some("a late proposal reached review after interruption".into());
            }
            if case["interrupt"].is_string() && case["interrupt"] != "active" {
                interrupt = Some(Instant::now());
                if case["interrupt"] == "speech" {
                    onset(&voice).await;
                } else {
                    engine.command(Command::TakeOver);
                }
            } else {
                approvals += 1;
                let grant = case["grant"] == true && approvals == 1 && desktop.grant_window.is_some();
                engine.command(if grant {
                    Command::Grant(pending)
                } else {
                    Command::Confirm(pending)
                });
            }
        } else if let Some(at) = interrupt
            && view.target.is_none()
            && cancel_us.is_none()
            && (case["interrupt"] == "speech" || desktop.paused)
        {
            cancel_us = Some(at.elapsed().as_micros() as u64);
            if !local && case["interrupt"] == "active" {
                // The adapter sends the next planned proposal only after takeover.
                assert!(voice.sound(Sound::Samples(vec![0; 1600])));
            }
        }
        if local {
            let pending = view.realtime.as_ref().unwrap().local_pending;
            if cancel_us.is_some() {
                break None;
            }
            if pending_turn && !pending {
                if read_only {
                    answer = Some(view.status);
                    break None;
                }
                if view.status.starts_with("已核验 ") {
                    break None;
                }
                break Some(view.status);
            }
            pending_turn = pending;
        }
        if view.status == "评测结束" {
            break None;
        }
    };
    let elapsed = started.map(|at| at.elapsed().as_millis() as u64);
    engine.command(Command::Shutdown);
    while views.recv().await.is_some() {}
    json!({"id":case["id"], "answer":answer, "stats":stats, "approvals":approvals, "nativeStatus":native_status,
        "paused":paused, "cancelUs":cancel_us, "elapsedMs":elapsed, "error":error})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the dedicated AppKit fixture, local adapter and macOS permissions; make eval-desktop"]
async fn desktop() {
    let permissions = crate::platform().permissions;
    assert!(permissions.accessibility(false), "需要宿主终端的辅助功能权限");
    assert!(permissions.screen_capture(false), "需要宿主终端的屏幕录制权限");
    let port = std::env::var("OSD_EVAL_PORT").unwrap().parse::<u16>().unwrap();
    let cases: Vec<Value> = serde_json::from_str(&std::env::var("OSD_EVAL_CASES").unwrap()).unwrap();
    let mut child = tokio::process::Command::new(std::env::var_os("OSD_EVAL_FIXTURE").unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let header = timeout(Duration::from_secs(10), output.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let rect: Value = serde_json::from_str(&header).unwrap();
    let mut fixture = Fixture {
        pid: child.id().unwrap() as i32,
        window: rect["window"].as_u64().unwrap() as u32,
        area: Rect {
            x: rect["x"].as_f64().unwrap(),
            y: rect["y"].as_f64().unwrap(),
            width: rect["width"].as_f64().unwrap(),
            height: rect["height"].as_f64().unwrap(),
        },
    };
    println!("EVAL_PID {}", std::process::id());
    for case in cases {
        let reset = format!("reset {}\n", case["hint"].as_str().unwrap());
        input.write_all(reset.as_bytes()).await.unwrap();
        let clean: Value = serde_json::from_str(&output.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(clean["events"], json!([]));
        assert_eq!(clean["selected"], json!([]));
        fixture.window = clean["window"].as_u64().unwrap() as u32;
        // A window number may be assigned before the visible AX hierarchy is hittable.
        // Wait before timing; never retry or relax a failed native action.
        timeout(Duration::from_secs(6), async {
            let mut stable = 0;
            while stable < 2 {
                sleep(Duration::from_millis(120)).await;
                let ready = fixture.window(fixture.position().unwrap()).is_ok_and(|tree| {
                    tree.controls
                        .iter()
                        .filter(|c| c.checked == Some(false))
                        .filter(|c| {
                            let p = c.target.point();
                            crate::ax::Element::at(objc2_core_foundation::CGPoint::new(p.x, p.y)).is_some_and(|e| {
                                e.pid() == Some(fixture.pid)
                                    && e.string(crate::ax::ROLE).as_deref() == Some("AXCheckBox")
                            })
                        })
                        .count()
                        == 6
                });
                stable = if ready { stable + 1 } else { 0 };
            }
        })
        .await
        .expect("评测窗口未就绪或被遮挡");
        let mut row = timeout(Duration::from_secs(80), trial(fixture, port, &case))
            .await
            .expect("desktop trial timed out");
        input.write_all(b"state\n").await.unwrap();
        row["actual"] = serde_json::from_str(&output.next_line().await.unwrap().unwrap()).unwrap();
        println!("EVAL_ROW {row}");
    }
    drop(input);
    timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap();
}

#[cfg(test)]
mod apps;
