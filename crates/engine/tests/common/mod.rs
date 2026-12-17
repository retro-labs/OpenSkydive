// SPDX-License-Identifier: GPL-3.0-only

//! A scripted host, model service, window and desktop around a real engine, for tests under
//! paused time.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openskydive_core::{Failure, ToolStatus};
use openskydive_engine::{
    Access, Command, Connection, Connector, Engine, HostSession, Keys, Line, Listener, Realtime, Revision, Said, Setup,
    Shell, ToolCall, View,
};
use openskydive_platform::fake::Fake;
use openskydive_platform::{BoxFuture, Point};
use tokio::time::sleep;

/// A scripted agent host. Replies arrive after `delay`, so tests can act in between.
pub struct Host {
    pub delay: Duration,
    pub reply: Mutex<Result<String, Failure>>,
    pub steer: Mutex<Result<Option<String>, Failure>>,
    pub sent: Mutex<Vec<(String, bool)>>,
    pub stops: Mutex<Vec<String>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            delay: Duration::from_secs(1),
            reply: Mutex::new(Ok("好的".into())),
            steer: Mutex::new(Ok(Some("宿主接受改口".into()))),
            sent: Mutex::default(),
            stops: Mutex::default(),
        }
    }
}

impl Connector for Host {
    fn sessions(&self) -> BoxFuture<'static, Result<Vec<HostSession>, Failure>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect(&self, _access: &Access) -> BoxFuture<'static, Result<Connection, Failure>> {
        Box::pin(async {
            Ok(Connection {
                session_id: "s-1".into(),
                key: "k".into(),
                images: true,
            })
        })
    }

    fn disconnect(&self) -> BoxFuture<'static, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn send(&self, _key: &str, text: &str, image: Option<&[u8]>) -> BoxFuture<'static, Result<String, Failure>> {
        self.sent.lock().unwrap().push((text.to_owned(), image.is_some()));
        let (delay, reply) = (self.delay, self.reply.lock().unwrap().clone());
        Box::pin(async move {
            sleep(delay).await;
            reply
        })
    }

    fn revise(&self, _key: &str, _mode: Revision, _text: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        let receipt = self.steer.lock().unwrap().clone();
        Box::pin(async { receipt })
    }

    fn stop(&self, key: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        self.stops.lock().unwrap().push(key.to_owned());
        Box::pin(async { Ok(Some("宿主接受取消 · 本应用移除 0 条，剩余 0 条".into())) })
    }

    fn share(&self) -> BoxFuture<'static, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn mcp_config(&self) -> Option<String> {
        None
    }

    fn shutdown(&self) {}
}

/// What a scripted realtime model service received on its one line.
#[derive(Default)]
struct Exchange {
    /// Gone once the engine hung up.
    listener: Mutex<Option<Arc<Listener>>>,
    tasks: Mutex<Vec<(String, String)>>,
    samples: AtomicUsize,
    credits: Mutex<Vec<(usize, bool)>>,
    frames: Mutex<Vec<Vec<u8>>>,
    observations: Mutex<Vec<String>>,
    receipts: Mutex<Vec<Receipt>>,
    answers: Mutex<Vec<(String, Result<String, String>)>>,
}

struct Wire(Arc<Exchange>);

#[derive(Clone, Debug)]
pub struct Receipt {
    pub id: String,
    pub status: Option<ToolStatus>,
    pub observation: Option<String>,
    pub controls: Option<openskydive_engine::ControlDelta>,
}

impl Line for Wire {
    fn task(&self, turn: &str, text: &str) {
        self.0.tasks.lock().unwrap().push((turn.into(), text.into()));
    }
    fn audio(&self, samples: &[i16]) {
        self.0.samples.fetch_add(samples.len(), Ordering::Relaxed);
    }

    fn played(&self, samples: usize, interrupt: bool) {
        self.0.credits.lock().unwrap().push((samples, interrupt));
    }

    fn frame(&self, jpeg: &[u8], observation: &str) {
        self.0.observations.lock().unwrap().push(observation.to_owned());
        self.0.frames.lock().unwrap().push(jpeg.to_vec());
    }

    fn answer(
        &self,
        call: &str,
        name: &str,
        outcome: Result<&str, &str>,
        status: Option<ToolStatus>,
        observation: Option<&str>,
        controls: Option<&openskydive_engine::ControlDelta>,
    ) {
        self.0.receipts.lock().unwrap().push(Receipt {
            id: call.into(),
            status,
            observation: observation.map(str::to_owned),
            controls: controls.cloned(),
        });
        let outcome = outcome.map(str::to_owned).map_err(str::to_owned);
        self.0.answers.lock().unwrap().push((name.to_owned(), outcome));
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        *self.0.listener.lock().unwrap() = None;
    }
}

/// A scripted realtime model service. Tests speak for the model with [`Service::say`].
#[derive(Default)]
pub struct Service {
    /// Why the next call is not answered.
    pub refusal: Mutex<Option<Failure>>,
    /// Every setup it was called with.
    pub setups: Mutex<Vec<Setup>>,
    /// Never answers the next calls, until false. A call given up on is counted in `abandoned`.
    pub stall: AtomicBool,
    pub abandoned: Arc<AtomicUsize>,
    /// The listener of every call that was answered, in order, also after the engine hung up.
    listeners: Arc<Mutex<Vec<Arc<Listener>>>>,
    exchange: Arc<Exchange>,
}

/// Counts a call that was dropped before it was answered.
struct Abandon(Arc<AtomicUsize>);

impl Drop for Abandon {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

impl Service {
    /// Whether the engine holds the line.
    pub fn connected(&self) -> bool {
        self.exchange.listener.lock().unwrap().is_some()
    }

    /// Speaks for the model. Returns false when the engine has hung up.
    pub fn say(&self, said: Said) -> bool {
        match &*self.exchange.listener.lock().unwrap() {
            Some(listener) => {
                listener(said);
                true
            }
            None => false,
        }
    }

    /// Speaks for the model of the `n`th answered call, however long ago it was hung up.
    pub fn say_late(&self, n: usize, said: Said) {
        let listener = self.listeners.lock().unwrap()[n].clone();
        listener(said);
    }

    pub fn call(&self, id: &str, name: &str, arguments: serde_json::Value) {
        assert!(self.say(Said::Call {
            id: id.into(),
            name: name.into(),
            arguments,
        }));
    }

    /// How many samples of sound arrived.
    pub fn samples(&self) -> usize {
        self.exchange.samples.load(Ordering::Relaxed)
    }

    pub fn credits(&self) -> Vec<(usize, bool)> {
        self.exchange.credits.lock().unwrap().clone()
    }

    pub fn frames(&self) -> Vec<Vec<u8>> {
        self.exchange.frames.lock().unwrap().clone()
    }

    pub fn observation(&self) -> String {
        self.exchange.observations.lock().unwrap().last().cloned().unwrap()
    }

    pub fn tasks(&self) -> Vec<(String, String)> {
        self.exchange.tasks.lock().unwrap().clone()
    }
    pub fn receipts(&self) -> Vec<Receipt> {
        self.exchange.receipts.lock().unwrap().clone()
    }

    /// The outcome of each call so far, by tool name.
    pub fn answers(&self) -> Vec<(String, Result<String, String>)> {
        self.exchange.answers.lock().unwrap().clone()
    }

    /// The names of the tools the model got in the last setup.
    pub fn tools(&self) -> Vec<&'static str> {
        let setups = self.setups.lock().unwrap();
        setups
            .last()
            .map_or_else(Vec::new, |setup| setup.tools.iter().map(|tool| tool.name).collect())
    }
}

impl Realtime for Service {
    fn open(&self, setup: Setup, listener: Listener) -> BoxFuture<'static, Result<Arc<dyn Line>, Failure>> {
        self.setups.lock().unwrap().push(setup);
        let refusal = self.refusal.lock().unwrap().clone();
        let exchange = self.exchange.clone();
        let (abandoned, listeners) = (self.abandoned.clone(), self.listeners.clone());
        let stall = self.stall.load(Ordering::Relaxed);
        Box::pin(async move {
            if stall {
                let _abandon = Abandon(abandoned);
                std::future::pending::<()>().await;
            }
            if let Some(failure) = refusal {
                return Err(failure);
            }
            let listener = Arc::new(listener);
            listeners.lock().unwrap().push(listener.clone());
            *exchange.listener.lock().unwrap() = Some(listener);
            Ok(Arc::new(Wire(exchange)) as Arc<dyn Line>)
        })
    }
}

#[derive(Default)]
pub struct Window {
    pub views: Mutex<Vec<View>>,
    pub annotations: Mutex<Vec<(Point, String)>>,
    pub reveals: Mutex<usize>,
    pub previews: Mutex<Vec<(u64, Vec<u8>)>>,
    pub restored: Mutex<Vec<String>>,
    pub sends: Mutex<usize>,
}

impl Shell for Window {
    fn render(&self, view: &View) {
        self.views.lock().unwrap().push(view.clone());
    }

    fn reveal(&self) {
        *self.reveals.lock().unwrap() += 1;
    }

    fn annotate(&self, point: Point, label: &str) {
        self.annotations.lock().unwrap().push((point, label.to_owned()));
    }

    fn clear_annotation(&self) {}

    fn restore_draft(&self, text: &str) {
        self.restored.lock().unwrap().push(text.to_owned());
    }

    fn send_draft(&self) {
        *self.sends.lock().unwrap() += 1;
    }

    fn copy(&self, _text: &str) {}

    fn preview(&self, tag: u64, jpeg: &[u8]) {
        self.previews.lock().unwrap().push((tag, jpeg.to_vec()));
    }
}

pub struct Bench {
    pub engine: Engine,
    pub desk: Arc<Fake>,
    pub host: Arc<Host>,
    pub service: Arc<Service>,
    pub window: Arc<Window>,
}

impl Bench {
    pub fn new(host: Host) -> Self {
        let (desk, host, window) = (Arc::new(Fake::default()), Arc::new(host), Arc::new(Window::default()));
        let service = Arc::new(Service::default());
        let keys = Keys {
            pick: "⌃⌥P".into(),
            voice: "⌃⌥R".into(),
        };
        let engine = Engine::start(desk.platform(), host.clone(), service.clone(), window.clone(), keys);
        Self {
            engine,
            desk,
            host,
            service,
            window,
        }
    }

    /// The state after everything already under way has finished.
    pub async fn view(&self) -> View {
        sleep(Duration::from_millis(1)).await;
        self.engine.view().await.unwrap()
    }

    pub async fn connect(&self, access: Access) {
        self.engine.connect(access).await.unwrap();
    }

    pub async fn pick(&self) -> String {
        self.engine.command(Command::Pick);
        self.view().await.target.expect("target sampled").id
    }

    pub async fn tool(
        &self,
        tool: &str,
        channel: &str,
        target: Option<&str>,
        action: Option<&str>,
    ) -> Result<String, Failure> {
        let call = ToolCall {
            tool: format!("openskydive_{tool}"),
            channel: channel.into(),
            target: target.map(Into::into),
            action: action.map(Into::into),
            x: None,
            y: None,
            label: None,
            text: None,
        };
        self.engine.tool(call).await.map(|reply| reply.text)
    }
}

pub fn trae() -> Access {
    Access::Trae {
        cwd: "/work/app".into(),
    }
}
