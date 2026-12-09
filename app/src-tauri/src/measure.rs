//! The computer's measure, from the settings: what the engine crate measures (`engine::measure`) with this computer's plans, the
//! commands of the window and the event that tells every change of its state. The numbers are in `<data>\measure.json`.

use crate::downloads::blocking;
use crate::bridge::BridgeError;
use crate::AppState;
use anyhow::{Context, Result};
use engine::measure::{Candidate, Measurer, Plan, State, World};
use engine_cfg::measure::{self, Again, Computer, File, Job, Summary};
use engine_cfg::EnginePlan;
use mango_common::{tr, Paths};
use tauri::{AppHandle, Manager};

/// The computer as the measure reads it: the models and plans of this computer.
struct Here(AppHandle);

impl Here {
    fn paths(&self) -> Result<Paths> {
        self.0.state::<AppState>().paths.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))
    }

    fn hardware(&self) -> Result<engine_cfg::Hardware> {
        engine_cfg::detect(&self.paths()?).with_context(|| tr!("Non riesco a guardare l'hardware di questo computer.", "Cannot look at the hardware of this computer."))
    }
}

impl World for Here {
    fn candidates(&self) -> Result<Vec<Candidate>> {
        let (paths, hw) = (self.paths()?, self.hardware()?);
        let default = measure::default_key(&paths)?;
        Ok(engine_cfg::models_view(&paths, &hw)?
            .into_iter()
            .filter(|m| m.present && m.verdict.fits)
            .map(|m| Candidate { default: m.key == default, key: m.key, label: m.label, bytes: m.bytes })
            .collect())
    }

    fn jobs(&self, models: &[String]) -> Result<Vec<Job>> {
        measure::jobs(&self.paths()?, &self.hardware()?, models)
    }

    fn jobs_again(&self, again: &[Again]) -> Result<Vec<Job>> {
        measure::jobs_again(&self.paths()?, &self.hardware()?, again)
    }

    fn sending(&self) -> bool {
        self.0.state::<AppState>().measure_send.get().is_some_and(|sender| sender.state().on)
    }

    fn plan(&self, job: &Job, port: u16) -> Result<EnginePlan> {
        let (paths, hw) = (self.paths()?, self.hardware()?);
        if job.today {
            return engine_cfg::plan_for(&paths, Some(&job.model), port, &hw, &[]);
        }
        engine_cfg::plan_at(&paths, &job.model, port, &hw, &job.place)
    }

    fn computer(&self) -> Result<Computer> {
        let hw = self.hardware()?;
        let system = engine_cfg::inspect::system();
        Ok(Computer {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            cpu: hw.cpu.name,
            cores: hw.cpu.cores,
            performance_cores: hw.cpu.performance_cores,
            ram_mib: hw.ram_mib,
            power_plan: system.power_plan.and_then(|p| serde_json::to_value(p.value).ok()).and_then(|v| v.as_str().map(str::to_string)),
            on_ac_power: system.on_ac_power.map(|p| p.value),
        })
    }

    fn summary(&self, file: &File) -> Result<Summary> {
        measure::summary(&self.paths()?, &self.hardware()?, file)
    }

    fn busy(&self) -> Option<String> {
        let st = self.0.state::<AppState>();
        // Before the start is over the model the app opens with has not been asked for yet: a measure now would find the engine free.
        if st.status.lock().unwrap().stage != "ready" {
            return Some(tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."));
        }
        if st.remote.lock().unwrap().is_some() {
            return Some(tr!(
                "Questo computer usa il motore di un altro PC: la misura si fa su quel PC.",
                "This computer uses the engine of another PC: measure on that PC."
            ));
        }
        st.models_move.is_busy().then(|| tr!("I modelli si stanno spostando: aspetta che finisca, poi misura.", "The models are being moved: wait for it to end, then measure."))
    }
}

/// Born with the engine manager. The state's every change reaches the window as the event `mango-measure`, whose detail is the state.
pub fn install(app: &AppHandle, paths: &Paths, manager: engine::EngineManager) -> Measurer {
    let told = app.clone();
    let measurer = Measurer::new(
        manager,
        std::sync::Arc::new(Here(app.clone())),
        engine_cfg::measure::Store::open(paths),
        Box::new(move |state: &State| {
            if let (Some(window), Ok(detail)) = (crate::main_window(&told), serde_json::to_string(state)) {
                let _ = window.eval(format!("window.dispatchEvent(new CustomEvent('mango-measure',{{detail:{detail}}}))"));
            }
            if state.status == engine::measure::Status::Idle && state.end.is_some() {
                crate::measure_send::measure_ended(&told);
            }
        }),
    );
    if let Some(quiet) = test_quiet() {
        measurer.set_quiet(quiet);
    }
    measurer
}

/// How long the engine must be quiet before a measure starts by itself, set by the tests of a build that is not the user's.
fn test_quiet() -> Option<std::time::Duration> {
    let ms = if cfg!(debug_assertions) { std::env::var("MANGO_MEASURE_AGAIN_QUIET_MS").ok().and_then(|v| v.parse().ok()) } else { None };
    ms.map(std::time::Duration::from_millis)
}

/// What changes the models or the engines a measure is trying waits for it: the sentence that says so, as an error.
pub(crate) fn refuse_while_measuring(app: &AppHandle) -> Result<()> {
    match app.state::<AppState>().measure.get().and_then(Measurer::busy) {
        Some(sentence) => Err(mango_common::user_error(&sentence, "measure in progress")),
        None => Ok(()),
    }
}

fn measurer(app: &AppHandle) -> Result<Measurer> {
    app.state::<AppState>().measure.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))
}

/// The models the measure can try: those on the computer that run here, with what loading each reads.
#[tauri::command]
pub async fn computer_measure_models(app: AppHandle) -> Result<Vec<Candidate>, BridgeError> {
    blocking(app, |app| measurer(app)?.candidates()).await
}

/// What measuring `models` would try and an estimate of how long each try takes. Nothing starts.
#[tauri::command]
pub async fn computer_measure_plan(app: AppHandle, models: Vec<String>) -> Result<Plan, BridgeError> {
    blocking(app, move |app| measurer(app)?.plan(&models)).await
}

/// Starts measuring `models`; it answers at once and the state tells the rest. It rejects with the sentence that says why it did
/// not start.
#[tauri::command]
pub async fn computer_measure(app: AppHandle, models: Vec<String>) -> Result<(), BridgeError> {
    blocking(app, move |app| measurer(app)?.start(models).map_err(anyhow::Error::new)).await
}

#[tauri::command]
pub async fn computer_measure_cancel(app: AppHandle) -> Result<(), BridgeError> {
    blocking(app, |app| {
        measurer(app)?.cancel();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn computer_measure_state(app: AppHandle) -> Result<State, BridgeError> {
    blocking(app, |app| Ok(measurer(app)?.state())).await
}

/// Takes the advice as a choice, like the user would: the plan changes from the next start.
#[tauri::command]
pub async fn computer_advice_apply(app: AppHandle, id: String) -> Result<(), BridgeError> {
    blocking(app, move |app| {
        let m = measurer(app)?;
        let paths = app.state::<AppState>().paths.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))?;
        measure::apply(&paths, &engine_cfg::detect(&paths)?, m.store().map_err(anyhow::Error::new)?, &id)?;
        crate::choices_changed(app);
        Ok(())
    })
    .await
}

/// Takes the advice away: what it changed goes back as it was, unless the user changed it since.
#[tauri::command]
pub async fn computer_advice_remove(app: AppHandle, id: String) -> Result<(), BridgeError> {
    blocking(app, move |app| {
        let m = measurer(app)?;
        let paths = app.state::<AppState>().paths.get().cloned().with_context(|| tr!("Mango Code si sta ancora avviando.", "Mango Code is still starting."))?;
        measure::remove(&paths, m.store().map_err(anyhow::Error::new)?, &id)?;
        crate::choices_changed(app);
        Ok(())
    })
    .await
}
