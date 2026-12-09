//! The engine's own memory fit, run before a model starts on dedicated cards (`engine_cfg::FitContext`): how much context the
//! cards hold now, with the arguments and the environment the engine itself is started with.

use crate::LoadStopped;
use anyhow::Result;
use engine_cfg::{EnginePlan, FitContext};
use mango_common::{tr, user_error};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The tool loads the model's header and the cards' drivers, about a second on a laptop's card; a long wait is a disk or a
/// driver that does not answer.
const TIMEOUT: Duration = Duration::from_secs(120);

/// What the tool writes when the memory of the cards cannot take the model with what `-ngl all` asks of it: the reason, then its
/// closing line, which is all it says when the model is refused before it got that far.
const DOES_NOT_FIT: [&str; 2] = ["failed to fit params to free device memory", "failed to fit CLI arguments to free memory"];

/// What the loader writes when the model's file cannot be read as a whole (a download that stopped, a part missing): its own words for
/// a cut file, and the GGUF reader's failures. «error loading model» alone is the loader's wrapper for any failure (an architecture the
/// engine does not know, too): it does not say the file is damaged.
const DAMAGED: [&str; 2] = ["corrupted or incomplete", "gguf_init_from_file"];

/// The cards cannot hold the model, even with the smallest context the agent works with.
#[derive(Debug)]
pub struct DoesNotFit {
    /// For the user: what the cards cannot do.
    pub sentence: String,
    detail: String,
}

impl std::fmt::Display for DoesNotFit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let processor = engine_cfg::on_the_processor();
        let remedy = tr!(
            "Chiudi i programmi che la usano, scegli un modello più piccolo, oppure {processor}.",
            "Close the programs that use it, choose a smaller model, or {processor}."
        );
        f.write_str(&mango_common::user_text(&format!("{} {remedy}", self.sentence), &self.detail))
    }
}

impl std::error::Error for DoesNotFit {}

enum Answer {
    /// The tool printed the context.
    Fits(u32),
    /// The tool says the model does not fit.
    Refused,
}

/// What the tool did: how it ended and what it wrote.
struct Ran {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

/// Runs the tool for `plan` with `args` and tells `log` (the engine's log file) what it was asked and what it said.
fn run(plan: &EnginePlan, fit: &FitContext, args: &[String], logs: &Path, log: &File, stop: &dyn Fn() -> bool) -> Result<Ran> {
    let mut cmd = Command::new(&fit.exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(mango_common::CREATE_NO_WINDOW);
    for k in &plan.spec.env_remove {
        cmd.env_remove(k);
    }
    for (k, v) in &plan.spec.env {
        cmd.env(k, v);
    }
    cmd.current_dir(plan.spec.cwd.as_deref().unwrap_or(logs));
    let mut child = cmd.spawn().map_err(|e| {
        user_error(
            &tr!(
                "Manca un file del motore, quello che misura la memoria delle schede video. Reinstalla l'applicazione.",
                "A file of the engine is missing, the one that measures the memory of the graphics cards. Reinstall the application."
            ),
            format!("{}: {e}", fit.exe.display()),
        )
    })?;
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = drain(Box::new(child.stdout.take().expect("piped")));
    let err = drain(Box::new(child.stderr.take().expect("piped")));
    let t0 = Instant::now();
    let status = loop {
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow::Error::new(LoadStopped));
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if t0.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(user_error(
                &tr!("Non riesco a misurare la memoria delle schede video: non risponde. Riprova.", "I can't measure the memory of the graphics cards: it does not answer. Try again."),
                format!("{} did not end in {} s", fit.exe.display(), TIMEOUT.as_secs()),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let mut written = log;
    let _ = write!(written, "llama-fit-params {}\n{stderr}{stdout}\n", args.join(" "));
    Ok(Ran { status, stdout, stderr })
}

/// What a tool that ended badly said: the model's file is damaged (an error, with the file's name and what to do), the cards cannot
/// hold the model (`Answer::Refused`), or something else (an error that asks to try again).
fn failed(fit: &FitContext, args: &[String], ran: &Ran) -> Result<Answer> {
    // The tool's log goes to either stream, according to its level.
    let said = format!("{}{}", ran.stderr, ran.stdout);
    let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(12)..].join("\n");
    if DAMAGED.iter().any(|w| said.contains(w)) {
        let file = args.iter().position(|a| a == "-m").and_then(|at| args.get(at + 1)).map(|m| m.rsplit(['\\', '/']).next().unwrap_or(m).to_string()).unwrap_or_default();
        let parts = if file.contains("-of-") { tr!(" (o una sua parte)", " (or one of its parts)") } else { String::new() };
        return Err(user_error(
            &tr!(
                "Il file del modello «{file}»{parts} è danneggiato o incompleto. Scaricalo di nuovo da Impostazioni › Modelli.",
                "The model file «{file}»{parts} is damaged or incomplete. Download it again from Settings › Models."
            ),
            tail,
        ));
    }
    if DOES_NOT_FIT.iter().any(|w| said.contains(w)) {
        return Ok(Answer::Refused);
    }
    Err(user_error(
        &tr!(
            "Non riesco a misurare la memoria delle schede video. Riprova; se succede ancora, apri i log di Mango Code.",
            "I can't measure the memory of the graphics cards. Try again; if it happens again, open the Mango Code logs."
        ),
        tr!(
            "llama-fit-params si è chiuso con il codice {} ({})\n{}",
            "llama-fit-params ended with code {} ({})\n{}",
            ran.status.code().map_or("?".into(), |c| c.to_string()),
            fit.exe.display(),
            tail
        ),
    ))
}

/// Asks the tool for `plan`: whether this context fits (`Some`), or the largest that does (`None`).
fn ask(plan: &EnginePlan, fit: &FitContext, ctx: Option<u32>, logs: &Path, log: &File, stop: &dyn Fn() -> bool) -> Result<Answer> {
    let args = fit.args(&plan.spec.args, ctx);
    let ran = run(plan, fit, &args, logs, log, stop)?;
    if ran.status.success() {
        return FitContext::printed(&ran.stdout).map(Answer::Fits).ok_or_else(|| {
            user_error(
                &tr!("Non riesco a leggere quanto contesto sta nelle schede video. Riprova.", "I can't read how much context fits in the graphics cards. Try again."),
                format!("llama-fit-params printed «{}»", ran.stdout.trim()),
            )
        });
    }
    failed(fit, &args, &ran)
}

/// What the tool projects `plan` takes on each card at `ctx` tokens, in MiB.
fn projected(plan: &EnginePlan, fit: &FitContext, ctx: u32, logs: &Path, log: &File, stop: &dyn Fn() -> bool) -> Result<Vec<u64>> {
    let args = fit.print_args(&plan.spec.args, ctx);
    let ran = run(plan, fit, &args, logs, log, stop)?;
    if ran.status.success() {
        let cards = FitContext::printed_memory(&ran.stdout);
        return match cards.is_empty() {
            false => Ok(cards),
            true => Err(user_error(
                &tr!("Non riesco a leggere quanta memoria chiede il modello nelle schede video. Riprova.", "I can't read how much memory the model takes in the graphics cards. Try again."),
                format!("llama-fit-params printed «{}»", ran.stdout.trim()),
            )),
        };
    }
    // A projection is made without asking what fits: a tool that refuses says something else is wrong.
    match failed(fit, &args, &ran)? {
        Answer::Refused | Answer::Fits(_) => Err(user_error(
            &tr!("Non riesco a misurare la memoria delle schede video. Riprova; se succede ancora, apri i log di Mango Code.", "I can't measure the memory of the graphics cards. Try again; if it happens again, open the Mango Code logs."),
            format!("llama-fit-params refused to print what {} ({}) takes at {ctx} tokens", plan.label, plan.key),
        )),
    }
}

/// What the engine projects for `plan` on its cards (`engine_cfg::FitCheck`), asked at the smallest context and at `large` together, with
/// the q8_0 cache: it holds the most, so what it says is whether the plan can run at all and up to which context, whatever cache the start
/// then takes. For the page, which has no start to wait for: the answer is kept per plan and the interface told.
pub fn check(plan: &EnginePlan, small: u32, large: u32, logs: &Path) -> engine_cfg::FitCheck {
    let outcome = (|| -> Result<engine_cfg::FitCheck> {
        let fit = plan.fit.clone().expect("a plan with a memory fit");
        let log = File::create(logs.join("fit-check.log")).map_err(|e| user_error(&tr!("Non riesco a scrivere nei log di Mango Code.", "I can't write in Mango Code's logs."), format!("{e}")))?;
        let mut q8 = plan.clone();
        if !q8.q8_cache() {
            q8.with_q8_cache();
        }
        let never = || false;
        let at = |ctx: u32| projected(&q8, &fit, ctx, logs, &log, &never);
        let (at_small, at_large) = match large > small {
            true => std::thread::scope(|s| {
                let small_run = s.spawn(|| at(small));
                let large_run = at(large);
                (small_run.join().expect("the run does not panic"), large_run)
            }),
            false => {
                let once = at(small)?;
                (Ok(once.clone()), Ok(once))
            }
        };
        let table = engine_cfg::FitTable { q8: true, small, large, at_small: at_small?, at_large: at_large? };
        Ok(engine_cfg::FitCheck::Projected { margins_mib: fit.margins_mib.clone(), tables: vec![table] })
    })();
    outcome.unwrap_or_else(|e| engine_cfg::FitCheck::Unreadable(mango_common::without_detail(&format!("{e:#}"))))
}

/// The largest context the cards hold for `plan` (at most what it asked for), `None` when not even the smallest does. The tool is
/// asked for it at once. With one card the tool lowers the context itself and a refusal is final; with several it refuses also when
/// it had to lower the context (`engine_cfg::fit`), so a refusal is checked at the smallest context and, if that fits, the largest
/// is looked for one context at a time.
fn largest(plan: &EnginePlan, fit: &FitContext, logs: &Path, log: &File, stop: &dyn Fn() -> bool) -> Result<Option<u32>> {
    let fits = |ctx: u32| -> Result<bool> { Ok(matches!(ask(plan, fit, Some(ctx), logs, log, stop)?, Answer::Fits(_))) };
    match ask(plan, fit, None, logs, log, stop)? {
        Answer::Fits(printed) if printed >= fit.min => return Ok(Some(fit.context(printed))),
        Answer::Fits(_) => return Ok(None),
        Answer::Refused if fit.devices.len() == 1 => return Ok(None),
        Answer::Refused => {}
    }
    if !fits(fit.min)? {
        return Ok(None);
    }
    if fits(fit.target)? {
        return Ok(Some(fit.target));
    }
    let (mut holds, mut over) = (fit.min, fit.target);
    while over - holds > fit.step {
        let middle = (holds + (over - holds) / 2) / fit.step * fit.step;
        if middle <= holds {
            break;
        }
        match fits(middle)? {
            true => holds = middle,
            false => over = middle,
        }
    }
    Ok(Some(holds))
}

/// The largest context the cards hold for `plan`, or `DoesNotFit` when not even the smallest does. A plan with the f16 cache, which
/// its estimate chose because the whole target held with it, takes the q8_0 cache when that holds more (the estimate's own rule).
pub(crate) fn context(plan: &mut EnginePlan, logs: &Path, log: &File, stop: &dyn Fn() -> bool) -> Result<u32> {
    let fit = plan.fit.clone().expect("a plan with a memory fit");
    let with_f16 = largest(plan, &fit, logs, log, stop)?;
    let short = with_f16.is_none_or(|ctx| ctx < fit.target);
    let best = match short && !plan.q8_cache() {
        true => {
            let mut q8 = plan.clone();
            q8.with_q8_cache();
            let with_q8 = largest(&q8, &fit, logs, log, stop)?;
            if with_q8 > with_f16 {
                *plan = q8;
            }
            with_q8.max(with_f16)
        }
        false => with_f16,
    };
    best.ok_or_else(|| {
        anyhow::Error::new(DoesNotFit {
            sentence: tr!("Il modello non ci sta nella memoria libera delle schede video.", "The model does not fit in the free memory of the graphics cards."),
            detail: format!("not even {} tokens of context fit", fit.min),
        })
    })
}
