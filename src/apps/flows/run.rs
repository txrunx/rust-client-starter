//! Runs flows step by step. Where a run stands is saved after each step, so it survives a restart.

use super::act::{act, Next};
use super::fill::Values;
use super::*;

/// id -> how it went.
const RUNS: TableDefinition<u64, &[u8]> = TableDefinition::new("flows_runs");
/// id -> what is left to do and all values so far. Only for runs that aren't over.
const STATES: TableDefinition<u64, &[u8]> = TableDefinition::new("flows_states");
/// (run, number) -> one step that was done.
const LOG: TableDefinition<(u64, u32), &[u8]> = TableDefinition::new("flows_log");
const BY_FLOW: TableDefinition<(u64, u64), ()> = TableDefinition::new("flows_by_flow");
/// (time, run) -> the runs that go on by themselves.
const DUE: TableDefinition<(u64, u64), ()> = TableDefinition::new("flows_due");

const AT_ONCE: usize = 8;
const MOST_DONE: u32 = 2000;
const MOST_VALUES: usize = 5_000_000;
const MOST_LOGGED: usize = 20_000;
pub const MOST_WAITING: usize = 1000;
const HIDDEN: &str = "•••";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage { Running, Waiting, Done, Failed, Stopped }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    pub flow: u64,
    pub began: u64,
    pub ended: Option<u64>,
    pub stage: Stage,
    /// When a waiting run goes on.
    pub until: Option<u64>,
    pub error: String,
    pub done: u32,
    /// The step it is at.
    pub step: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Frame {
    steps: Vec<Step>,
    next: usize,
    /// For "Repeat for each": the list and where it is.
    each: Option<(Vec<Value>, usize)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct State {
    values: Map<String, Value>,
    stack: Vec<Frame>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Logged {
    pub step: u64,
    pub name: String,
    pub at: u64,
    pub ms: u64,
    pub ok: bool,
    pub used: Value,
    pub gave: Value,
    /// Names in brackets that led to nothing.
    pub missing: Vec<String>,
    /// The number of the entry, inside "Repeat for each".
    pub number: Option<usize>,
}

impl State {
    fn next(&mut self) -> Option<Step> {
        while let Some(frame) = self.stack.last_mut() {
            if let Some(step) = frame.steps.get(frame.next) {
                frame.next += 1;
                return Some(step.clone());
            }
            if let Some((items, at)) = &mut frame.each {
                *at += 1;
                if *at < items.len() { frame.next = 0; continue }
            }
            self.stack.pop();
        }
        None
    }

    fn item(&self) -> Option<(&Value, usize)> {
        self.stack.iter().rev().find_map(|f| f.each.as_ref()).and_then(|(items, at)| Some((items.get(*at)?, at + 1)))
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(RUNS)?;
    w.0.open_table(STATES)?;
    w.0.open_table(LOG)?;
    w.0.open_table(BY_FLOW)?;
    w.0.open_table(DUE)?;
    Ok(())
}

fn put<T: Serialize>(w: &Writer, table: TableDefinition<u64, &[u8]>, id: u64, value: &T) -> Result<()> {
    w.0.open_table(table)?.insert(id, serde_json::to_vec(value)?.as_slice())?;
    Ok(())
}

/// Puts a new run in the line. It begins within a moment.
pub fn begin(w: &Writer, flow: &Flow, trigger: Value) -> Result<u64> {
    if w.0.open_table(DUE)?.len()? >= MOST_WAITING as u64 { return Err(AppError::new(StatusCode::TOO_MANY_REQUESTS, "Too many runs are waiting. Try again later")) }
    let id = w.next_id("flows_runs")?;
    let run = Run { id, flow: flow.id, began: now_ms(), ended: None, stage: Stage::Running, until: None, error: String::new(), done: 0, step: 0 };
    let state = State { values: [("trigger".to_owned(), trigger)].into_iter().collect(), stack: vec![Frame { steps: flow.steps.clone(), next: 0, each: None }] };
    put(w, RUNS, id, &run)?;
    put(w, STATES, id, &state)?;
    w.0.open_table(BY_FLOW)?.insert((flow.id, id), ())?;
    w.0.open_table(DUE)?.insert((0, id), ())?;
    Ok(id)
}

pub fn load(r: &Reader, id: u64) -> Result<Run> {
    let bytes = r.0.open_table(RUNS)?.get(id)?.map(|b| b.value().to_vec());
    Ok(serde_json::from_slice(&require(bytes, "Run")?)?)
}

pub fn log(r: &Reader, id: u64) -> Result<Vec<Logged>> {
    let table = r.0.open_table(LOG)?;
    let range = table.range((id, 0)..=(id, u32::MAX))?;
    range.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

/// The newest runs of a flow first.
pub fn of_flow(r: &Reader, flow: u64, most: usize) -> Result<Vec<Run>> {
    let table = r.0.open_table(BY_FLOW)?;
    let ids = table.range((flow, 0)..=(flow, u64::MAX))?.rev().take(most).map(|row| Ok(row?.0.value().1)).collect::<Result<Vec<_>>>()?;
    ids.into_iter().map(|id| load(r, id)).collect()
}

/// What started this run, to start it again.
pub fn trigger_of(r: &Reader, id: u64) -> Result<Value> {
    let first = r.0.open_table(LOG)?.get((id, 0))?.map(|b| serde_json::from_slice::<Logged>(b.value())).transpose()?;
    Ok(first.map_or(Value::Null, |l| l.gave))
}

fn end(w: &Writer, run: &mut Run, stage: Stage, error: String) -> Result<()> {
    (run.stage, run.error, run.ended, run.until) = (stage, error, Some(now_ms()), None);
    w.0.open_table(STATES)?.remove(run.id)?;
    put(w, RUNS, run.id, run)
}

pub fn stop(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        let bytes = w.0.open_table(RUNS)?.get(id)?.map(|b| b.value().to_vec());
        let mut run: Run = serde_json::from_slice(&require(bytes, "Run")?)?;
        if run.ended.is_some() { return Err(AppError::conflict("This run is already over")) }
        w.0.open_table(DUE)?.retain(|key, _| key.1 != id)?;
        end(w, &mut run, Stage::Stopped, String::new())
    })
}

/// Forgets everything about these runs.
fn forget(w: &Writer, runs: &[(u64, u64)]) -> Result<()> {
    for (flow, id) in runs {
        w.0.open_table(RUNS)?.remove(id)?;
        w.0.open_table(STATES)?.remove(id)?;
        w.0.open_table(BY_FLOW)?.remove((*flow, *id))?;
        w.0.open_table(LOG)?.retain_in((*id, 0)..=(*id, u32::MAX), |_, _| false)?;
        w.0.open_table(DUE)?.retain(|key, _| key.1 != *id)?;
    }
    Ok(())
}

pub fn forget_flow(w: &Writer, flow: u64) -> Result<()> {
    let runs = w.0.open_table(BY_FLOW)?.range((flow, 0)..=(flow, u64::MAX))?.map(|row| Ok(row?.0.value())).collect::<Result<Vec<_>>>()?;
    forget(w, &runs)
}

pub fn forget_before(app: &App, before: u64) -> Result<()> {
    app.db.write(|w| {
        let mut old = Vec::new();
        for row in w.0.open_table(RUNS)?.iter()? {
            let run: Run = serde_json::from_slice(row?.1.value())?;
            // The numbers go up with time, so everything after this is newer.
            if run.began > before { break }
            if run.ended.is_some_and(|at| at < before) { old.push((run.flow, run.id)); }
        }
        forget(w, &old)
    })
}

/// After a restart: a step that was in the middle may have done its work or not, so a person has to decide.
pub fn after_restart(app: &App) -> Result<()> {
    app.db.write(|w| {
        let due: BTreeSet<u64> = w.0.open_table(DUE)?.iter()?.map(|row| Ok(row?.0.value().1)).collect::<Result<_>>()?;
        let open: Vec<u64> = w.0.open_table(STATES)?.iter()?.map(|row| Ok(row?.0.value())).collect::<Result<_>>()?;
        for id in open.into_iter().filter(|id| !due.contains(id)) {
            let bytes = w.0.open_table(RUNS)?.get(id)?.map(|b| b.value().to_vec());
            if let Some(bytes) = bytes { end(w, &mut serde_json::from_slice(&bytes)?, Stage::Failed, "The program was stopped in the middle of this step".into())?; }
        }
        Ok(())
    })
}

/// Takes the next run out of the line.
fn take(app: &App) -> Result<Option<u64>> {
    let now = now_ms();
    // Looking doesn't need a write, and nearly always there is nothing.
    let is_due = app.db.read(|r| { let first = r.0.open_table(DUE)?.first()?.map(|f| f.0.value()); Ok(first.is_some_and(|f| f.0 <= now)) })?;
    if !is_due { return Ok(None) }
    app.db.write(|w| {
        let mut due = w.0.open_table(DUE)?;
        let first = due.first()?.map(|f| f.0.value()).filter(|f| f.0 <= now);
        if let Some(first) = first { due.remove(first)?; }
        Ok(first.map(|f| f.1))
    })
}

/// Starts what is due, up to 8 at once. Waits for free places, so nothing is lost.
pub async fn work_off(app: &App, slots: &Arc<Semaphore>) -> Result<()> {
    loop {
        let Ok(slot) = slots.clone().try_acquire_owned() else { return Ok(()) };
        let Some(id) = take(app)? else { return Ok(()) };
        let app = app.clone();
        tokio::spawn(async move {
            let done = tokio::spawn(go_on(app.clone(), id)).await.unwrap_or_else(|e| Err(AppError::internal(e)));
            if let Err(e) = done { eprintln!("a run failed: {}", e.message); let _ = fail_hard(&app, id); }
            drop(slot);
            app.apps.flows.wake.notify_one();
        });
    }
}

pub fn slots() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(AT_ONCE))
}

fn fail_hard(app: &App, id: u64) -> Result<()> {
    let mut run = app.db.read(|r| load(r, id))?;
    if run.ended.is_some() { return Ok(()) }
    app.db.write(|w| end(w, &mut run, Stage::Failed, "Something went wrong on the server".into()))
}

/// Replaces every secret, so the history can be read by anyone who may see the flow.
fn hidden(value: &Value, secrets: &BTreeMap<String, String>) -> Value {
    match value {
        // In an address, a secret is written with codes like %2F.
        Value::String(s) => secrets.values().fold(s.clone(), |t, secret| t.replace(secret.as_str(), HIDDEN).replace(&fill::encoded(secret), HIDDEN)).into(),
        Value::Array(list) => list.iter().map(|v| hidden(v, secrets)).collect(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), hidden(v, secrets))).collect::<Map<_, _>>().into(),
        other => other.clone(),
    }
}

fn logged(value: &Value, secrets: &BTreeMap<String, String>) -> Value {
    let value = hidden(value, secrets);
    let text = value.to_string();
    if text.len() <= MOST_LOGGED { value } else { steps::cut(&text, 4000).into() }
}

async fn go_on(app: App, id: u64) -> Result<()> {
    let (mut run, mut state, name) = app.db.read(|r| {
        let run = load(r, id)?;
        let state: State = serde_json::from_slice(&require(r.0.open_table(STATES)?.get(id)?.map(|b| b.value().to_vec()), "Run")?)?;
        let name = r.get::<Flow>(FLOWS, run.flow)?.map_or(String::new(), |f| f.name);
        Ok((run, state, name))
    })?;
    (run.stage, run.until) = (Stage::Running, None);
    if run.done == 0 {
        let secrets = app.db.read(secrets)?;
        let trigger = state.values.get("trigger").cloned().unwrap_or(Value::Null);
        let first = Logged { step: 0, name: "Start".into(), at: run.began, ms: 0, ok: true, used: Value::Null, gave: hidden(&trigger, &secrets), missing: vec![], number: None };
        app.db.write(|w| { w.0.open_table(LOG)?.insert((id, 0), serde_json::to_vec(&first)?.as_slice())?; Ok(()) })?;
    }
    loop {
        let Some(step) = state.next() else { return app.db.write(|w| end_if_open(w, &mut run, Stage::Done, String::new())) };
        if run.done >= MOST_DONE { return failed(&app, &mut run, &name, "The flow did 2000 steps, so it was stopped. Is something repeating too often?".into()) }
        (run.step, run.done) = (step.id, run.done + 1);
        // Someone may have stopped it in the meantime.
        let is_open = app.db.write(|w| {
            let is_open = w.0.open_table(STATES)?.get(id)?.is_some();
            if is_open { put(w, RUNS, id, &run)?; }
            Ok(is_open)
        })?;
        if !is_open { return Ok(()) }
        let secrets = app.db.read(secrets)?;
        let (at, item) = (now_ms(), state.item().map(|(v, n)| (v.clone(), n)));
        let values = Values { app: &app, known: &state.values, item: item.as_ref().map(|(v, n)| (v, *n)), secrets: &secrets, missing: Mutex::new(BTreeSet::new()) };
        let done = act(&step.action, &values).await;
        let missing: Vec<String> = std::mem::take(&mut *values.missing.lock().unwrap()).into_iter().collect();
        let (gave, next, error) = match done.result {
            Ok((gave, next)) => (gave, next, None),
            Err(error) => { let error = text_hidden(&error, &secrets); (json!({ "error": error }), Next::On, Some(error)) }
        };
        let title = if step.name.is_empty() { step.action.title().to_owned() } else { step.name.clone() };
        let entry = Logged {
            step: step.id, name: title.clone(), at, ms: now_ms().saturating_sub(at), ok: error.is_none(), used: logged(&done.used, &secrets), gave: logged(&gave, &secrets),
            missing, number: item.as_ref().map(|i| i.1),
        };
        let until = match next { Next::Later(until) => Some(until), _ => None };
        let is_end = matches!(next, Next::Stop);
        state.values.insert(format!("step{}", step.id), gave);
        match next {
            Next::Inside(steps) if !steps.is_empty() => state.stack.push(Frame { steps, next: 0, each: None }),
            Next::Each(items, steps) if !steps.is_empty() && !items.is_empty() => state.stack.push(Frame { steps, next: 0, each: Some((items, 0)) }),
            _ => {}
        }
        let bytes = serde_json::to_vec(&state)?;
        run.until = until;
        if until.is_some() { run.stage = Stage::Waiting; }
        let is_open = app.db.write(|w| {
            w.0.open_table(LOG)?.insert((id, run.done), serde_json::to_vec(&entry)?.as_slice())?;
            keep_sample(w, run.flow, &format!("step{}", step.id), &entry.gave)?;
            if let Some((value, _)) = &item { keep_sample(w, run.flow, "item", &logged(value, &secrets))?; }
            if w.0.open_table(STATES)?.get(id)?.is_none() { return Ok(false) }
            w.0.open_table(STATES)?.insert(id, bytes.as_slice())?;
            put(w, RUNS, id, &run)?;
            if let Some(until) = until { w.0.open_table(DUE)?.insert((until, id), ())?; }
            Ok(true)
        })?;
        if !is_open || until.is_some() { return Ok(()) }
        if is_end { return app.db.write(|w| end_if_open(w, &mut run, Stage::Done, String::new())) }
        if let Some(error) = error.filter(|_| !step.go_on) { return failed(&app, &mut run, &name, format!("{title}: {error}")) }
        if bytes.len() > MOST_VALUES { return failed(&app, &mut run, &name, "The values of this run got too big".into()) }
    }
}

fn text_hidden(text: &str, secrets: &BTreeMap<String, String>) -> String {
    fill::text_of(&hidden(&text.into(), secrets))
}

fn end_if_open(w: &Writer, run: &mut Run, stage: Stage, error: String) -> Result<()> {
    let is_open = w.0.open_table(STATES)?.get(run.id)?.is_some();
    if is_open { end(w, run, stage, error) } else { Ok(()) }
}

fn failed(app: &App, run: &mut Run, name: &str, error: String) -> Result<()> {
    app.db.write(|w| end_if_open(w, run, Stage::Failed, error.clone()))?;
    alerts::send(app, FAILED, format!("The automation \"{name}\" stopped. {error}"));
    Ok(())
}

/// Lets a waiting run go on right away.
#[cfg(test)]
pub fn hurry(app: &App) {
    app.db.write(|w| {
        let mut due = w.0.open_table(DUE)?;
        let all: Vec<(u64, u64)> = due.iter()?.map(|row| Ok(row?.0.value())).collect::<Result<_>>()?;
        due.retain(|_, _| false)?;
        for (_, id) in all { due.insert((0, id), ())?; }
        Ok(())
    }).unwrap();
}

/// As if the program was stopped in the middle of a step.
#[cfg(test)]
pub fn break_off(app: &App) {
    app.db.write(|w| Ok(w.0.open_table(DUE)?.retain(|_, _| false)?)).unwrap();
}
