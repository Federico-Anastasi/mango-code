//! The sending of the computer's measures, from the settings: what the engine crate sends (`engine::measure_send`) with this computer's
//! description, the commands of the window and the event that tells every change. Off until the user turns it on; the choice is
//! `computer.measure_send` in `choices.json`, the queue and what was sent are in `<data>\measure-send.json`.

use crate::bridge::BridgeError;
use crate::downloads::blocking;
use crate::AppState;
use anyhow::{Context, Result};
use engine::measure_send::{Sender, Settings, State, World};
use engine_cfg::inspect;
use engine_cfg::measure_send::{Describer, Item, Machine, Timings};
use engine_cfg::measure_send_file::SendStore;
use engine_cfg::{EnginePlan, Hardware};
use mango_common::{tr, Paths};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

struct Here {
    app: AppHandle,
    /// The computer as the objects describe it: read once, the first time something is to be sent or shown.
    machine: Mutex<Option<Arc<Machine>>>,
}

impl Here {
    fn paths(&self) -> Result<Paths> {
        self.app.state::<AppState>().paths.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))
    }

    /// The hardware as the plans read it now (the user's choices count in it), and the description of the computer.
    fn computer(&self) -> Result<(Paths, Hardware, Arc<Machine>)> {
        let paths = self.paths()?;
        let hw = engine_cfg::detect(&paths).with_context(|| tr!("Non riesco a guardare l'hardware di questo computer.", "Cannot look at the hardware of this computer."))?;
        let mut kept = self.machine.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(machine) = kept.as_ref() {
            return Ok((paths, hw, machine.clone()));
        }
        let machine = Arc::new(Machine::of(&inspect::read(None)?, &hw).with_context(|| tr!("Il computer ha un nome che non si può inviare.", "A name of the computer cannot be sent."))?);
        *kept = Some(machine.clone());
        Ok((paths, hw, machine))
    }

    fn measure_file(&self) -> Arc<engine_cfg::measure::File> {
        self.app.state::<AppState>().measure.get().map_or_else(Default::default, |m| m.file())
    }
}

impl World for Here {
    fn consent(&self) -> Result<bool> {
        Ok(engine_cfg::choices::read(&self.paths()?)?.computer.measure_send)
    }

    fn save_consent(&self, on: bool) -> Result<()> {
        engine_cfg::choices::set_measure_send(&self.paths()?, on)
    }

    fn rows(&self) -> Result<Vec<Item>> {
        let ((paths, hw, machine), file) = (self.computer()?, self.measure_file());
        Describer { paths: &paths, hw: &hw, machine: &machine, app: env!("CARGO_PKG_VERSION") }.rows(&file)
    }

    fn reply(&self, plan: &EnginePlan, timings: &Timings) -> Result<Option<Item>> {
        let ((paths, hw, machine), file) = (self.computer()?, self.measure_file());
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        Describer { paths: &paths, hw: &hw, machine: &machine, app: env!("CARGO_PKG_VERSION") }.reply(plan, timings, file.bandwidth.map(|b| b.gib_s), &today)
    }

    fn log(&self, line: serde_json::Value) {
        if let Some(manager) = self.app.state::<AppState>().engine.get() {
            manager.log(line);
        }
    }
}

/// `MANGO_MEASURE_SEND_URL`: another address for the measures, only in a development build and only on this PC (the integration
/// tests send to a server of their own).
fn test_endpoint() -> Option<String> {
    let address = if cfg!(debug_assertions) { std::env::var("MANGO_MEASURE_SEND_URL").ok()? } else { return None };
    let host = address.strip_prefix("http://")?.split(['/', ':', '@', '?', '#']).next()?;
    if address.contains('@') {
        return None;
    }
    matches!(host, "127.0.0.1" | "localhost").then_some(address)
}

/// Born with the engine manager and the measure, whose file it reads. Every change of the state reaches the window as the event
/// `mango-measure-send`, whose detail is the state; the manager tells it the replies of the conversations.
pub fn install(app: &AppHandle, paths: &Paths, manager: &engine::EngineManager) -> Sender {
    let told = app.clone();
    let mut settings = Settings::standard();
    if let Some(endpoint) = test_endpoint() {
        settings.endpoint = endpoint;
    }
    let sender = Sender::new(
        Arc::new(Here { app: app.clone(), machine: Mutex::new(None) }),
        SendStore::open(paths),
        settings,
        Box::new(move |state: &State| {
            if let (Some(window), Ok(detail)) = (crate::main_window(&told), serde_json::to_string(state)) {
                let _ = window.eval(format!("window.dispatchEvent(new CustomEvent('mango-measure-send',{{detail:{detail}}}))"));
            }
            // With the sending on, the rows to measure again are measured by themselves: it is asked whenever the sending turns on.
            if let (true, Some(measure)) = (state.on, told.state::<AppState>().measure.get()) {
                measure.consider_again();
            }
        }),
    );
    manager.set_reply_observer(Arc::new(sender.clone()));
    sender
}

fn sender(app: &AppHandle) -> Result<Sender> {
    app.state::<AppState>().measure_send.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))
}

/// A measure ended: what is new in its rows goes, if the sending is on.
pub fn measure_ended(app: &AppHandle) {
    if let Ok(sender) = sender(app) {
        sender.measured();
    }
}

/// The choices were written: whether the sending is on is read again.
pub fn choices_changed(app: &AppHandle) {
    if let Ok(sender) = sender(app) {
        sender.refresh_consent();
    }
}

#[derive(Serialize)]
pub struct Preview {
    pub items: Vec<Item>,
}

/// `{ on, sent, pending, last }`: whether the sending is on, the combinations the server has, the objects that wait for the network
/// and when the last one went through.
#[tauri::command]
pub async fn computer_measure_send_state(app: AppHandle) -> Result<State, BridgeError> {
    blocking(app, |app| Ok(sender(app)?.state())).await
}

/// Turns the sending on or off and answers the new state; turning it off empties the queue. It rejects with the sentence that says why
/// it could not be turned on.
#[tauri::command]
pub async fn computer_measure_send_set(app: AppHandle, on: bool) -> Result<State, BridgeError> {
    blocking(app, move |app| sender(app)?.set(on)).await
}

/// The objects that the rows of the measure give now, exactly as they would be sent.
#[tauri::command]
pub async fn computer_measure_send_preview(app: AppHandle) -> Result<Preview, BridgeError> {
    blocking(app, |app| Ok(Preview { items: sender(app)?.preview()? })).await
}
