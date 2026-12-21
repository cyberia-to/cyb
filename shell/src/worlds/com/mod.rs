pub mod nushell_to_stream;
use nushell_to_stream::{StreamMsg, pipeline_to_chunks};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::ecs::system::SystemState;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;

use nu_cli::{eval_source, gather_parent_env_vars};
use nu_cmd_lang::create_default_context;
use nu_command::add_shell_command_context;
use nu_engine::env::convert_env_values;
use nu_parser::parse;
use nu_protocol::debugger::WithoutDebug;
use nu_protocol::engine::{EngineState, Redirection, Stack, StateWorkingSet};
use nu_protocol::{OutDest, PipelineData, Signals};
use nu_std::load_standard_library;

use prysm::{StreamScrollback, dispatch, theme};
use tape::Chunk;

use super::{ComInbox, ComSay, Notice, Speaker, WorldState};
use crate::shell::chrome::{CHROME_BOTTOM_H, CHROME_TOP_H, ContentRoot};

const G: f32 = theme::G;

const NU_ENV_SOURCE: &str = include_str!("../../../assets/nu-config/env.nu");
const NU_CONFIG_SOURCE: &str = include_str!("../../../assets/nu-config/config.nu");

// ── Plugin ────────────────────────────────────────────────────────────────────

pub struct ComWorldPlugin;

impl Plugin for ComWorldPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(WorldState::Com), setup_terminal)
            .add_systems(OnExit(WorldState::Com), destroy_terminal)
            // Not gated on being in com: the other worlds write here while you
            // are looking at them, and the record has to be waiting when you
            // arrive. com's tree is hidden between visits, never torn down.
            .add_systems(Update, drain_com_inbox)
            // `CYB_RUN="..."` submits one line through the same path typing
            // does — commander, routing, echo, cast — for scripted runs.
            .add_systems(
                PostStartup,
                |mut pending: ResMut<crate::worlds::PendingShellCmd>, identity: Option<Res<crate::worlds::identity::Identity>>| {
                    if let Ok(cmd) = std::env::var("CYB_RUN") {
                        if !cmd.trim().is_empty() {
                            pending.0 = Some(crate::worlds::SubmittedCommand { line: cmd, identity: identity.as_deref().cloned() });
                        }
                    }
                },
            )
            .add_systems(Update, terminal_update.run_if(in_state(WorldState::Com)));
    }
}

// ── Nushell engine ────────────────────────────────────────────────────────────

struct NuShellEngine {
    engine_state: EngineState,
    stack: Stack,
}

// ── Line buffer ───────────────────────────────────────────────────────────────

// ── NonSend state ─────────────────────────────────────────────────────────────

struct TerminalNonSendState {
    nu_engine: Option<NuShellEngine>,
    eval_rx: Option<std::sync::mpsc::Receiver<StreamMsg>>,
    engine_rx: Option<std::sync::mpsc::Receiver<NuShellEngine>>,
    eval_in_progress: bool,
    ctrlc_flag: Arc<AtomicBool>,
    wheel_cursor: bevy::ecs::message::MessageCursor<MouseWheel>,
    // UI entity IDs (the tree is built once and hidden between visits)
    root_entity: Entity,
    scrollback_entity: Entity,
    scroll_area_entity: Entity,
    scroll_offset: f32,
    /// Follow the tail: new output scrolls into view until the reader
    /// scrolls up, and resumes when they scroll back down to the end.
    stick_to_bottom: bool,
    /// The command currently running, so its completion can be announced by
    /// name from wherever you happen to be looking.
    last_cmd: String,
    host_run: Option<HostRun>,
    /// The text entity of a reply currently streaming in, if one is open.
    stream_row: Option<Entity>,
}

// ── Nushell init ──────────────────────────────────────────────────────────────

fn init_nushell_engine() -> NuShellEngine {
    let engine_state = create_default_context();
    let mut engine_state = add_shell_command_context(engine_state);

    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/"));
    let _ = std::env::set_current_dir(&home);

    {
        let current_path = std::env::var("PATH").unwrap_or_default();
        let home_str = home.to_string_lossy();
        let extra_paths = [
            format!("{}/.cargo/bin", home_str),
            "/opt/homebrew/bin".to_string(),
            "/opt/homebrew/sbin".to_string(),
            "/usr/local/bin".to_string(),
            "/usr/local/sbin".to_string(),
            format!("{}/.local/bin", home_str),
            format!("{}/go/bin", home_str),
            format!("{}/.deno/bin", home_str),
        ];
        let mut paths: Vec<&str> = extra_paths.iter().map(|s| s.as_str()).collect();
        for p in current_path.split(':') {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        unsafe {
            std::env::set_var("PATH", paths.join(":"));
        }
    }

    gather_parent_env_vars(&mut engine_state, &home);

    if let Err(e) = load_standard_library(&mut engine_state) {
        warn!("Failed to load nu standard library: {:?}", e);
    }

    let mut stack = Stack::new();

    eval_source(
        &mut engine_state,
        &mut stack,
        NU_ENV_SOURCE.as_bytes(),
        "env.nu",
        PipelineData::empty(),
        false,
    );
    eval_source(
        &mut engine_state,
        &mut stack,
        NU_CONFIG_SOURCE.as_bytes(),
        "config.nu",
        PipelineData::empty(),
        false,
    );

    {
        let mut config: nu_protocol::Config = (*engine_state.get_config()).as_ref().clone();
        config.use_ansi_coloring = nu_protocol::config::UseAnsiColoring::False;
        engine_state.set_config(config);
    }

    if let Err(e) = convert_env_values(&mut engine_state, &mut stack) {
        warn!("Failed to convert env values: {:?}", e);
    }

    info!("Nushell engine initialized");
    NuShellEngine {
        engine_state,
        stack,
    }
}

fn wire_ctrlc_signal(engine: &mut NuShellEngine, flag: Arc<AtomicBool>) {
    engine.engine_state.set_signals(Signals::new(flag));
}

/// Build the prompt text: cwd display (no ANSI, just text).
fn prompt_text(_engine: &NuShellEngine) -> String {
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "~".to_string());
    if let Ok(home) = std::env::var("HOME") {
        if cwd.starts_with(&home) {
            return format!("~{} > ", &cwd[home.len()..]);
        }
    }
    format!("{} > ", cwd)
}

// ── Eval thread ───────────────────────────────────────────────────────────────

fn evaluate_and_capture(
    engine: &mut NuShellEngine,
    input: &str,
    tx: &std::sync::mpsc::SyncSender<StreamMsg>,
) -> Option<String> {
    let input_bytes = input.as_bytes();

    let mut working_set = StateWorkingSet::new(&engine.engine_state);
    let block = parse(&mut working_set, Some("input"), input_bytes, false);

    if let Some(err) = working_set.parse_errors.first() {
        return Some(format!("Parse error: {:?}", err));
    }

    let delta = working_set.render();
    if let Err(e) = engine.engine_state.merge_delta(delta) {
        return Some(format!("Merge error: {:?}", e));
    }

    let pipeline_data = {
        let mut guard = engine.stack.push_redirection(
            Some(Redirection::Pipe(OutDest::Pipe)),
            Some(Redirection::Pipe(OutDest::Pipe)),
        );

        let result = nu_engine::eval_block::<WithoutDebug>(
            &engine.engine_state,
            &mut guard,
            &block,
            PipelineData::empty(),
        );

        match result {
            Ok(exec_data) => exec_data.body,
            Err(e) => {
                return Some(e.to_string());
            }
        }
    };

    pipeline_to_chunks(
        pipeline_data,
        &mut engine.engine_state,
        &mut engine.stack,
        tx,
    );
    None
}

/// A trusted local shell request launches once. The interpreter is the worker;
/// it inherits the captured engine state and runs on this device. Cancellation
/// is cooperative (Nushell Ctrl-C), not an OS sandbox or hard preemption claim.
struct HostRun {
    identity: crate::worlds::identity::Identity,
    request: [u8;32],
    tape: Vec<u8>,
    total_bytes: u64,
    truncated: bool,
}
impl HostRun {
    fn observe(&mut self, chunk: &Chunk) {
        let bytes = chunk.encode();
        self.total_bytes = self.total_bytes.saturating_add(bytes.len() as u64);
        // Keep whole tape frames. Record omission explicitly, never emit a
        // truncated frame or allocate an unbounded transcript.
        if !self.truncated && self.tape.len() + bytes.len() <= 256 * 1024 {
            self.tape.extend_from_slice(&bytes);
        } else { self.truncated = true; }
    }
    fn finish(self, error: Option<String>) -> Result<(),String> {
        let result = serde_json::to_vec(&serde_json::json!({
            "schema":"cyb/shell-result/1", "request":self.request,
            "tape_hex":crate::worlds::identity::hex(&self.tape),
            "total_bytes":self.total_bytes, "truncated":self.truncated,
            "error":error.map(|e|e.chars().take(2048).collect::<String>())
        })).map_err(|e|e.to_string())?;
        self.identity.complete_host(self.request,result)
    }
}
fn dispatch_eval(
    state: &mut TerminalNonSendState,
    input: String,
    identity: crate::worlds::identity::Identity,
    action: cyb_core::robot::PendingAction,
) -> Result<(),String> {
    if action.kind != "shell/eval" || action.payload != input.as_bytes() { return Err("shell input differs from admission".into()); }
    if state.nu_engine.is_none() || state.eval_in_progress { return Err("shell worker unavailable".into()); }
    let (tx, rx) = std::sync::mpsc::sync_channel::<StreamMsg>(64);
    let (engine_tx, engine_rx) = std::sync::mpsc::channel::<NuShellEngine>();
    // Creating the worker is the physical host effect under the fresh grant
    // guard. A background worker cannot mint a fresh call from this receipt.
    let spawned = identity.launch_host(&action, || {
        let mut engine = state.nu_engine.take().expect("checked engine");
        std::thread::Builder::new().name("cyb-shell".into()).spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(expr) = input.strip_prefix("rune ") {
                    rune_eval_to_chunks(expr,&tx)
                } else { evaluate_and_capture(&mut engine, &input, &tx) }
            }));
            match outcome {
                Ok(error) => { let _ = engine_tx.send(engine); let _ = tx.send(StreamMsg::Done { error }); }
                Err(_) => { let _ = tx.send(StreamMsg::Done { error: Some("shell worker panicked; effects may have occurred".into()) }); }
            }
        })
    })?;
    if let Err(e) = spawned {
        let mut engine=init_nushell_engine();
        wire_ctrlc_signal(&mut engine,state.ctrlc_flag.clone());
        state.nu_engine=Some(engine);
        return Err(format!("worker launch failed; engine reset: {e}"));
    }
    state.host_run=Some(HostRun { identity, request:action.request, tape:Vec::new(), total_bytes:0, truncated:false });
    state.eval_rx=Some(rx); state.engine_rx=Some(engine_rx);
    state.eval_in_progress=true; state.stick_to_bottom=true;
    Ok(())
}

/// The terminal's rune `Host`: performs the `emit` act by decoding the chunk
/// noun and pushing it straight into the stream — so a program emits chunks *as
/// it runs*, not only at the end. The explicit shell/eval grant covers local
/// rendering. Unsupported host acts fail rather than fabricate successful work.
struct TerminalHost<'a> {
    tx: &'a std::sync::mpsc::SyncSender<StreamMsg>,
    emitted: usize,
}

impl rune_interp::Host for TerminalHost<'_> {
    fn perform(
        &mut self,
        act: u64,
        args: &rune_ast::Noun,
        _caps: &rune_ast::Noun,
    ) -> Result<rune_ast::Noun, rune_interp::InterpError> {
        if act == rune_ast::act::EMIT {
            for c in rune_prysm::noun_to_chunks(args) {
                self.emitted += 1;
                let _ = self.tx.send(StreamMsg::Chunk(c));
            }
        }
        if act != rune_ast::act::EMIT {
            return Err(rune_interp::InterpError { message: "terminal supports emit only".into() });
        }
        Ok(rune_ast::Noun::Atom(0))
    }
}

/// Parse → lower → interpret a rune expression against a minimal subject,
/// performing `emit` acts live via `TerminalHost`. After evaluation, any chunks
/// the result *itself* decodes to (the `col(text(..))` style) are rendered too.
/// Returns `Some(msg)` on error.
fn rune_eval_to_chunks(expr: &str, tx: &std::sync::mpsc::SyncSender<StreamMsg>) -> Option<String> {
    let ast = match rune_parse::parse(expr) {
        Ok(a) => a,
        Err(e) => return Some(format!("rune parse error: {}", e.message)),
    };
    let formula = match rune_lower::lower(ast) {
        Ok(n) => n,
        Err(e) => return Some(format!("rune lower error: {}", e.message)),
    };
    let subject = rune_subject::Subject::minimal().to_noun();

    let mut host = TerminalHost { tx, emitted: 0 };
    let result = match rune_interp::eval_with_host(&subject, &formula, &mut host) {
        Ok(n) => n,
        Err(e) => return Some(format!("rune eval error: {}", e.message)),
    };

    let final_chunks = rune_prysm::noun_to_chunks(&result);
    for c in &final_chunks {
        let _ = tx.send(StreamMsg::Chunk(c.clone()));
    }
    // Nothing emitted and nothing returned to render → show the raw noun
    // (e.g. `rune add(2, 3)` → 5).
    if host.emitted == 0 && final_chunks.is_empty() {
        let _ = tx.send(StreamMsg::Chunk(Chunk::text(&noun_text(&result))));
    }
    None
}

/// Render a noun in `[head tail]` display form (atoms as decimals).
fn noun_text(n: &rune_ast::Noun) -> String {
    match n {
        rune_ast::Noun::Atom(a) => a.to_string(),
        rune_ast::Noun::Cell(h, t) => format!("[{} {}]", noun_text(h), noun_text(t)),
    }
}

// ── poll_eval_results ─────────────────────────────────────────────────────────

fn poll_eval_results(world: &mut World) {
    let Some(state) = world.get_non_send_resource_mut::<TerminalNonSendState>() else {
        return;
    };
    let state = state.into_inner();
    if !state.eval_in_progress {
        return;
    }

    // Drain all pending messages into local vecs
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut done_error: Option<Option<String>> = None;

    loop {
        let Some(ref rx) = state.eval_rx else { break };
        match rx.try_recv() {
            Ok(StreamMsg::Chunk(chunk)) => {
                if let Some(run)=state.host_run.as_mut() { run.observe(&chunk); }
                chunks.push(chunk);
                if chunks.len() >= 64 { break; }
            },
            Ok(StreamMsg::Done { error }) => {
                done_error = Some(error);
                break;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                warn!("Eval thread disconnected — restarting engine");
                state.eval_in_progress = false;
                // No terminal observation: the durable dispatch remains unknown.
                state.host_run = None;
                state.eval_rx = None;
                state.ctrlc_flag.store(false, Ordering::Relaxed);
                let mut engine = init_nushell_engine();
                wire_ctrlc_signal(&mut engine, state.ctrlc_flag.clone());
                state.nu_engine = Some(engine);
                return;
            }
        }
    }

    let scrollback_entity = state.scrollback_entity;
    let terminal_error = done_error.clone().flatten();
    let completion = if done_error.is_some() { state.host_run.take() } else { None };
    let (engine_back, returned_engine) = if done_error.is_some() {
        // Retrieve engine from the return channel (sent before Done by the eval thread)
        let eng = state.engine_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        state.eval_rx = None;
        state.engine_rx = None;
        state.eval_in_progress = false;
        state.ctrlc_flag.store(false, Ordering::Relaxed);
        state.stick_to_bottom = true;
        (true, eng)
    } else {
        (false, None)
    };

    // Add status chunk at end-of-command
    let finished = engine_back.then(|| state.last_cmd.clone());
    if engine_back {
        chunks.push(Chunk::status(if terminal_error.is_some() { 1 } else { 0 }));
    }

    let persistence_error = completion.and_then(|run|run.finish(terminal_error.clone()).err());
    // Say so under the address bar. The output itself stays here in com; this
    // is only the fact that it is over, for whoever is looking elsewhere.
    if let Some(cmd) = finished {
        if !cmd.is_empty() {
            world.resource_mut::<Notice>().show(match &terminal_error { Some(e)=>format!("{cmd}: {e}"), None=>format!("done: {cmd}") });
        }
    }

    if let Some(e)=persistence_error {
        world.resource_mut::<Notice>().show(format!("shell result persistence: {e}"));
    }

    // Dispatch all chunks to Bevy widgets via the typed molecule match
    if !chunks.is_empty() {
        let mut ss: SystemState<Commands> = SystemState::new(world);
        let mut commands = ss.get_mut(world);
        for chunk in &chunks {
            dispatch(&mut commands, scrollback_entity, chunk);
        }
        ss.apply(world);
    }

    if engine_back {
        let mut engine = returned_engine.unwrap_or_else(|| {
            warn!("Engine not returned from eval thread (panic?), reinitializing");
            init_nushell_engine()
        });
        let state = world
            .get_non_send_resource_mut::<TerminalNonSendState>()
            .unwrap()
            .into_inner();
        wire_ctrlc_signal(&mut engine, state.ctrlc_flag.clone());
        state.nu_engine = Some(engine);
        publish_prompt(world);
    }
}

/// Run what the commander sent.
///
/// com has no input of its own: the chrome commander is the one line in cyb,
/// on every screen, and this world is where its history lives. A submitted
/// line arrives as `PendingShellCmd`, gets echoed into the scrollback, and
/// runs — the same path whichever world it was typed from.
fn run_pending_command(world: &mut World) {
    let pending = world
        .get_resource_mut::<crate::worlds::PendingShellCmd>()
        .and_then(|mut p| p.0.take());
    let Some(crate::worlds::SubmittedCommand { line: mut cmd, identity: captured }) = pending else { return };
    // Commands can contain secrets (vault routes below). Do not log the input.

    if cmd.trim().is_empty() {
        return;
    }

    // `snapshot` is the session's own verb: write the whole graph as a
    // CT-0-ready .graph container and say where it landed.
    if cmd.trim() == "snapshot" {
        let shared = world.resource::<crate::worlds::SharedGraphSession>().clone();
        let said = match crate::worlds::snapshot::export(&shared) {
            Ok((path, signals, links)) => {
                format!(
                    "snapshot: {} ({signals} signals, {links} links)",
                    path.display()
                )
            }
            Err(e) => format!("snapshot failed: {e}"),
        };
        world
            .resource_mut::<crate::worlds::Notice>()
            .show(said.clone());
        world
            .resource_mut::<crate::worlds::ComInbox>()
            .say(crate::worlds::Speaker::System, said);
        return;
    }

    if crate::worlds::identity::command(world, &cmd) { return; }
    // Robot name is local graph configuration and needs no synthetic root signer.
    if let Some(name) = cmd.trim().strip_prefix("name ") {
        let registry = world.resource::<crate::worlds::identity::RobotRegistry>().0.clone();
        let result = crate::worlds::identity::nonce().and_then(|request| registry.rename(request, name.trim()));
        let said = match result {
            Ok(_) => {
                world.resource_mut::<bevy::prelude::NextState<crate::worlds::WorldState>>()
                    .set(crate::worlds::WorldState::Robot);
                world.resource_mut::<crate::worlds::identity::RobotRegistry>().set_changed();
                format!("I am {} now", name.trim())
            }
            Err(e) => format!("name: {e}"),
        };
        world.resource_mut::<crate::worlds::Notice>().show(said.clone());
        world.resource_mut::<crate::worlds::ComInbox>().say(crate::worlds::Speaker::System, said);
        return;
    }

    // `pay <to> <amount>` — real money moves on the chain. The response
    // carries endpoint acceptance; sigma shows the scoped balance.
    if let Some(rest) = cmd.trim().strip_prefix("pay ") {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let said = if words.len() != 2 {
            "pay <to> <amount>".to_string()
        } else if let Ok(amount) = words[1].parse::<u64>() {
            let hub = world
                .resource::<crate::worlds::body::BodyLinkHub>()
                .0
                .clone();
            let money = world
                .resource::<crate::worlds::sigma::chain::ChainMoney>()
                .clone();
            let Some(who) = captured.clone() else {
                world.resource_mut::<Notice>().show("command had no native attachment when submitted"); return;
            };
            match crate::worlds::sigma::chain::chain_endpoint(&hub, &who) {
                Ok(endpoint) => match money.pay(endpoint, who, world.resource::<crate::worlds::SharedGraphSession>(), words[0].to_string(), amount) {
                    Ok(request) => format!("payment queued as {}; receipt lands in sigma", crate::worlds::identity::hex(&request)),
                    Err(e) => format!("pay: {e}"),
                },
                Err(e) => format!("pay: {e}"),
            }
        } else {
            "pay: amount must be a number".to_string()
        };
        world
            .resource_mut::<crate::worlds::Notice>()
            .show(said.clone());
        world
            .resource_mut::<crate::worlds::ComInbox>()
            .say(crate::worlds::Speaker::System, said);
        return;
    }

    // `cast <from> <to> [amount]` — a deliberate link, by hand. It lands
    // in the local session like every other signal; the relay carries it to
    // the chain, where one signal is one block.
    if let Some(rest) = cmd.trim().strip_prefix("cast ") {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let said = if words.len() < 2 {
            "cast <from> <to> [amount]".to_string()
        } else {
            let amount: u64 = words.get(2).and_then(|a| a.parse().ok()).unwrap_or(1);
            use crate::worlds::content;
            let shared = world.resource::<crate::worlds::SharedGraphSession>().clone();
            let Some(who) = captured.clone() else {
                world.resource_mut::<Notice>().show("command had no native attachment when submitted"); return;
            };
            let neuron = who.neuron;
            let cast = crate::worlds::content::cast(&shared, &who, [words[0], words[1]], |session| {
                session.cast_weighted(
                    neuron,
                    [(
                        content::particle_of(words[0]),
                        content::particle_of(words[1]),
                        amount,
                    )],
                )
            });
            match cast {
                Ok(_) => {
                    shared.bump();
                    format!(
                        "cast {} -> {} ({amount}) - the relay will block it",
                        words[0], words[1]
                    )
                }
                Err(e) => format!("cast failed: {e:?}"),
            }
        };
        world
            .resource_mut::<crate::worlds::Notice>()
            .show(said.clone());
        world
            .resource_mut::<crate::worlds::ComInbox>()
            .say(crate::worlds::Speaker::System, said);
        return;
    }

    // `net ...` — the network configurator speaks through the commander.
    if cmd.trim() == "net" || cmd.trim().starts_with("net ") {
        let rest = cmd
            .trim()
            .strip_prefix("net")
            .unwrap_or("")
            .trim()
            .to_string();
        let hub = world
            .resource::<crate::worlds::body::BodyLinkHub>()
            .0
            .clone();
        let said = crate::worlds::body::networks::handle_command(&rest, &hub);
        world
            .resource_mut::<crate::worlds::Notice>()
            .show(said.clone());
        world
            .resource_mut::<crate::worlds::ComInbox>()
            .say(crate::worlds::Speaker::System, said);
        return;
    }

    // The vault outranks everything: its lines carry secrets, and this is
    // the LAST moment before a command is echoed, remembered and cast to
    // the graph. Whatever the vault says back is safe to say out loud;
    // the line itself is dropped here and now.
    if cmd.trim() == "vault" {
        world
            .resource_mut::<bevy::prelude::NextState<crate::worlds::WorldState>>()
            .set(crate::worlds::WorldState::Vault);
        return;
    }
    if let Some(rest) = cmd.trim().strip_prefix("vault ") {
        let said = crate::worlds::vault::handle_command(rest, captured.as_ref());
        zeroize::Zeroize::zeroize(&mut cmd);
        world
            .resource_mut::<crate::worlds::Notice>()
            .show(said.clone());
        world
            .resource_mut::<crate::worlds::ComInbox>()
            .say(crate::worlds::Speaker::System, said);
        return;
    }

    // A question outranks a command: `? ...` and `ask ...` go to soma
    // explicitly, and a line whose first word is nothing this shell can run
    // goes there too. Typing `privet` into a box whose placeholder says
    // "ask, search, transact" should get an answer, not
    // `External command failed` in a red bar.
    if crate::worlds::soma_bridge::command(world, &cmd, captured.clone()) { return; }
    let to_soma = crate::worlds::soma_bridge::parse_ask(&cmd)
        .map(str::to_string)
        .or_else(|| {
            let state = world.get_non_send_resource::<TerminalNonSendState>()?;
            let engine = state.nu_engine.as_ref()?;
            (!resolves_in_shell(&engine.engine_state, &cmd)).then(|| cmd.clone())
        });
    if let Some(q) = to_soma {
        if let Some(who) = captured.clone() { crate::worlds::soma_bridge::ask_as(world, &q, who); }
        else { world.resource_mut::<Notice>().show("question had no native attachment when submitted"); }
        return;
    }

    let (scrollback_entity, busy) = {
        let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() else {
            return;
        };
        (state.scrollback_entity, state.eval_in_progress)
    };
    if busy {
        warn!("com: dropped {cmd:?} — eval in progress");
        return;
    }

    let prompt = {
        let state = world
            .get_non_send_resource::<TerminalNonSendState>()
            .unwrap();
        state
            .nu_engine
            .as_ref()
            .map(prompt_text)
            .unwrap_or_default()
    };
    world.spawn((
        Text::new(format!("{prompt}{cmd}")),
        TextFont {
            font_size: theme::BODY,
            ..default()
        },
        TextColor(theme::TEXT_DIM),
        Node {
            margin: UiRect::vertical(Val::Px(2.0)),
            ..default()
        },
        ChildOf(scrollback_entity),
    ));
    // The explicit host request and its bounded tape result belong to the
    // original attachment. Neither is re-authored under a later UI selection.
    let Some(who) = captured else {
        world.resource_mut::<Notice>().show("command had no native attachment when submitted"); return;
    };
    let action = match who.admit_host("shell/eval", cmd.as_bytes().to_vec()) {
        Ok(action) => action,
        Err(e) => { world.resource_mut::<Notice>().show(format!("shell admission: {e}")); return; }
    };
    {
        use crate::worlds::content;
        let shared = world.resource::<crate::worlds::SharedGraphSession>().clone();
        let neuron = who.neuron;
        let cast = crate::worlds::content::cast(&shared, &who, [cmd.as_str()], |session| {
            session.cast(
                neuron,
                [(content::com_anchor(), content::particle_of(&cmd))],
            )
        });
        match cast {
            Ok(_) => shared.bump(),
            Err(e) => {
                warn!("com: history cast failed: {e}");
                world.resource_mut::<crate::worlds::Notice>().show("command history persistence failed");
            },
        }
    }

    let state = world
        .get_non_send_resource_mut::<TerminalNonSendState>()
        .unwrap()
        .into_inner();
    state.last_cmd = cmd.clone();
    if let Err(e) = dispatch_eval(state, cmd, who, action) {
        world.resource_mut::<Notice>().show(format!("shell launch: {e}"));
    }
}

/// Write what the other worlds have said into the scrollback.
///
/// Side carries the speaker: what you asked for on the left, what came back on
/// the right. Nothing else distinguishes them, which is the point — a wall of
/// events with no shape to it is what the sigma page had, and nobody reads it.
fn drain_com_inbox(world: &mut World) {
    let lines = {
        let Some(mut inbox) = world.get_resource_mut::<ComInbox>() else {
            return;
        };
        if inbox.0.is_empty() {
            return;
        }
        std::mem::take(&mut inbox.0)
    };

    // com may not have been opened yet, in which case there is nowhere to put
    // these. Hold them rather than drop them.
    let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() else {
        world.resource_mut::<ComInbox>().0 = lines;
        return;
    };
    let scrollback = state.scrollback_entity;

    for say in lines {
        let identity = match &say {
            ComSay::LineAt(_, _, identity) | ComSay::StreamEndAt(_, identity) => Some(identity.clone()),
            _ => None,
        };
        match say {
            ComSay::Line(who, text) | ComSay::LineAt(who, text, _) => {
                persist_log_line_as(world, &text, identity.as_ref());
                spawn_said_row(world, scrollback, who, text);
            }
            ComSay::Note(text) => {
                persist_log_line(world, &text);
                spawn_note_row(world, scrollback, text);
            }
            // A streamed reply is one system row whose text grows as the
            // model writes. The row exists from the first instant, so the
            // reply visibly *starts* — the difference between a mind at work
            // and a frozen app.
            ComSay::StreamStart => {
                let entity = spawn_said_row(world, scrollback, Speaker::System, String::new());
                let state = world
                    .get_non_send_resource_mut::<TerminalNonSendState>()
                    .unwrap()
                    .into_inner();
                state.stream_row = entity.into();
            }
            ComSay::StreamDelta(delta) => {
                let row = world
                    .get_non_send_resource::<TerminalNonSendState>()
                    .and_then(|s| s.stream_row);
                match row.and_then(|e| world.get_mut::<Text>(e)) {
                    Some(mut text) => text.0.push_str(&delta),
                    // A delta with no open row (com opened mid-answer):
                    // better a plain line than a lost piece.
                    None => {
                        spawn_said_row(world, scrollback, Speaker::System, delta);
                    }
                }
            }
            ComSay::StreamEnd(fin) | ComSay::StreamEndAt(fin, _) => {
                persist_log_line_as(world, &fin, identity.as_ref());
                let row = world
                    .get_non_send_resource_mut::<TerminalNonSendState>()
                    .unwrap()
                    .into_inner()
                    .stream_row
                    .take();
                if let Some(mut text) = row.and_then(|e| world.get_mut::<Text>(e)) {
                    text.0 = fin;
                }
            }
        }
    }

    // A line arriving is news; follow it.
    if let Some(state) = world.get_non_send_resource_mut::<TerminalNonSendState>() {
        state.into_inner().stick_to_bottom = true;
    }
}

/// Would nushell recognise this line's head word as something it can run?
///
/// Declared commands (builtins, aliases, custom defs) count, and so do
/// executables on PATH or by explicit path. Expression-looking lines —
/// digits, operators, variables, subexpressions — count as shell too, so
/// `1 + 2` and `$env.HOME | print` stay maths and pipes. What is left over —
/// a bare word the shell has never heard of — is somebody talking, and
/// talking is soma's job.
fn resolves_in_shell(engine_state: &EngineState, line: &str) -> bool {
    let Some(head) = line.split_whitespace().next() else {
        return true;
    };

    // Expressions and syntax that only make sense in the shell.
    let first = head.chars().next().unwrap_or(' ');
    if first.is_ascii_digit() || "$([{\"'-.~/^".contains(first) {
        return true;
    }
    // Multi-word command heads (`str join`, `into int`) resolve as the first
    // two words; a declared name wins at any length.
    let two: String = line
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    if engine_state.find_decl(two.as_bytes(), &[]).is_some()
        || engine_state.find_decl(head.as_bytes(), &[]).is_some()
    {
        return true;
    }
    // A real binary on PATH.
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            if !dir.is_empty() && std::path::Path::new(dir).join(head).is_file() {
                return true;
            }
        }
    }
    false
}

/// Publish the shell's prompt so the commander can wear it. The commander is
/// com's prompt line wherever it is drawn.
fn publish_prompt(world: &mut World) {
    let prompt = {
        let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() else {
            return;
        };
        state.nu_engine.as_ref().map(prompt_text)
    };
    let Some(prompt) = prompt else { return };
    if let Some(mut res) = world.get_resource_mut::<crate::shell::chrome::ComPrompt>() {
        if res.0 != prompt {
            res.0 = prompt;
        }
    }
}

// ── Setup ─────────────────────────────────────────────────────────────────────

fn setup_terminal(world: &mut World) {
    // Already built on an earlier visit — unhide the same tree.
    if let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() {
        let root_entity = state.root_entity;
        set_terminal_visible(world, root_entity, true);
        publish_prompt(world);
        info!("Com resumed");
        return;
    }

    // First entry: create entities and state
    let ctrlc_flag = Arc::new(AtomicBool::new(false));
    let mut nu_engine = init_nushell_engine();
    wire_ctrlc_signal(&mut nu_engine, ctrlc_flag.clone());

    // Create persistent entities (not children of root yet — will be attached below)
    let scrollback_entity = world
        .spawn((
            StreamScrollback::default(),
            // Top-aligned and free to grow. Bottom-aligning it (flex-end plus a
            // full-height minimum) pushed overflow off the top of the clip, where
            // no scroll position can reach it — which is why long output only
            // ever showed its first screen.
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                // A flex child shrinks to its container by default, so the
                // scrollback was squeezed to exactly the viewport: it never
                // overflowed, max_scroll stayed zero, and the tail was
                // unreachable. It must keep its content height.
                flex_shrink: 0.0,
                row_gap: Val::Px(1.0),
                ..default()
            },
        ))
        .id();
    // Build the UI tree
    let (root_entity, scroll_area_entity) = spawn_terminal_ui(world, scrollback_entity);
    replay_from_graph(world, scrollback_entity);

    world.insert_non_send_resource(TerminalNonSendState {
        nu_engine: Some(nu_engine),
        eval_rx: None,
        engine_rx: None,
        eval_in_progress: false,
        wheel_cursor: Default::default(),
        ctrlc_flag,
        root_entity,
        scrollback_entity,
        scroll_area_entity,
        scroll_offset: 0.0,
        stick_to_bottom: true,
        last_cmd: String::new(),
        host_run: None,
        stream_row: None,
    });

    info!("Com world initialized");
}

fn spawn_terminal_ui(world: &mut World, scrollback_entity: Entity) -> (Entity, Entity) {
    // Root container: the band between the chrome bars (ContentRoot keeps
    // top/bottom tracking the bars' true heights, safe areas included).
    let root = world
        .spawn((
            ContentRoot,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(CHROME_TOP_H),
                bottom: Val::Px(CHROME_BOTTOM_H),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                // The root takes the whole viewport and the column inside it
                // carries the measure, so a narrow screen keeps every pixel.
                align_items: AlignItems::Center,
                overflow: Overflow::clip_y(),
                ..default()
            },
            BackgroundColor(theme::DARK_BASE),
        ))
        .id();

    // Scrollback area (flex-grow, scrolled via ScrollPosition)
    let scroll_area = world
        .spawn((
            Node {
                flex_grow: 1.0,
                width: Val::Percent(100.0),
                max_width: Val::Px(theme::MEASURE),
                flex_direction: FlexDirection::Column,
                // Scroll, not clip: bevy_ui ignores ScrollPosition unless an axis
                // is actually declared scrollable, so a clipping node stays fixed
                // at the top however the position is set.
                overflow: Overflow::scroll_y(),
                padding: UiRect::all(Val::Px(G)),
                ..default()
            },
            ScrollPosition::default(),
            ChildOf(root),
        ))
        .id();

    // Attach scrollback entity into scroll area
    world
        .entity_mut(scrollback_entity)
        .insert(ChildOf(scroll_area));

    (root, scroll_area)
}

/// Every line that lands in the log is a particle on the chain. The
/// screen is the chain, not a window onto a recent slice of it.

fn persist_log_line(world: &mut World, text: &str) { persist_log_line_as(world, text, None); }

fn persist_log_line_as(world: &mut World, text: &str, identity: Option<&crate::worlds::identity::Identity>) {
    if text.is_empty() {
        return;
    }
    let shared = world.resource::<crate::worlds::SharedGraphSession>().clone();
    let Some(who) = identity.cloned().or_else(|| crate::worlds::identity::require(world)) else { return; };
    let neuron = who.neuron;
    let cast = crate::worlds::content::cast(&shared, &who, [text], |session| {
        session.cast(
            neuron,
            [(
                crate::worlds::content::com_anchor(),
                crate::worlds::content::particle_of(text),
            )],
        )
    });
    match cast {
        Ok(_) => shared.bump(),
        Err(e) => {
            warn!("com: log persist failed: {e}");
            world.resource_mut::<crate::worlds::Notice>().show("log persistence failed");
        },
    }
}

fn replay_from_graph(world: &mut World, scrollback: Entity) {
    use crate::worlds::content;

    let shared = world.resource::<crate::worlds::SharedGraphSession>().clone();
    let texts = match content::load(&shared) {
        Ok(texts) => texts,
        Err(e) => {
            world.resource_mut::<crate::worlds::Notice>().show(format!("history: {e}"));
            warn!("history: {e}");
            return;
        }
    };
    let com_anchor = content::com_anchor();

    // Collect renderable rows first: the session lock must not be held while
    // spawning UI, and classification needs no world access.
    enum Row {
        Cmd(String),
        Said(Speaker, String),
        Note(String),
    }
    let mut rows: Vec<Row> = Vec::new();
    {
        let session = shared.session.lock().expect("shared session poisoned");
        // Two chains, one record: the pre-keypair neuron's history first (the
        // older era), then the identity's own. The past does not vanish
        // because the signer grew up.
        let registry = world.resource::<crate::worlds::identity::RobotRegistry>().0.robot();
        let mut eras = vec![crate::worlds::local_neuron()];
        if let Ok(robot) = registry {
            eras.extend(robot.attachments.iter().filter_map(|a| a.binding.subject.native()));
        }
        eras.sort(); eras.dedup();
        let mut signals: Vec<&_> = Vec::new();
        for neuron in eras.iter() {
            if let Some(chain) = session.graph().chains.get(neuron) {
                signals.extend(chain.entries.values());
            }
        }
        // The worlds' own particles, for recognising attention casts.
        let world_particles: std::collections::HashMap<[u8; 32], &'static str> = [
            WorldState::Graph,
            WorldState::Com,
            WorldState::Robot,
            WorldState::Sigma,
            WorldState::Models,
        ]
        .into_iter()
        .map(|w| {
            let name = crate::worlds::attention::world_name(w);
            (content::particle_of(name), name)
        })
        .collect();
        for sig in signals.into_iter() {
            let links = &sig.links;
            // A command: one link off com's anchor.
            if links.len() == 1 && links[0].from == com_anchor {
                if let Some(text) = texts.get(&links[0].to) {
                    rows.push(Row::Cmd(text.clone()));
                }
                continue;
            }
            // Attention: one weighted link between two worlds.
            if links.len() == 1 {
                if let (Some(from), Some(to)) = (
                    world_particles.get(&links[0].from),
                    world_particles.get(&links[0].to),
                ) {
                    rows.push(Row::Note(format!("-> {to}  ({from} {}s)", links[0].amount)));
                    continue;
                }
            }
            // A soma exchange: thread → question, question → answer, weave.
            if links.len() >= 2 && links[1].from == links[0].to {
                if let (Some(q), Some(a)) = (texts.get(&links[0].to), texts.get(&links[1].to)) {
                    rows.push(Row::Said(Speaker::User, q.clone()));
                    rows.push(Row::Said(Speaker::System, a.clone()));
                }
                continue;
            }
            // Anything else on the chain — money and whatever comes after —
            // is graph, not conversation; brain shows it.
        }
    }

    if rows.is_empty() {
        return;
    }
    let n = rows.len();
    for row in rows {
        match row {
            Row::Cmd(text) => {
                world.spawn((
                    Text::new(format!("> {text}")),
                    TextFont {
                        font_size: theme::BODY,
                        ..default()
                    },
                    TextColor(theme::TEXT_DIM),
                    Node {
                        margin: UiRect::vertical(Val::Px(2.0)),
                        ..default()
                    },
                    ChildOf(scrollback),
                ));
            }
            Row::Said(who, text) => {
                spawn_said_row(world, scrollback, who, text);
            }
            Row::Note(text) => {
                spawn_note_row(world, scrollback, text);
            }
        }
    }
    // A quiet seam between then and now.
    world.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            margin: UiRect::vertical(Val::Px(theme::G)),
            ..default()
        },
        BackgroundColor(theme::BORDER),
        ChildOf(scrollback),
    ));
    info!("com: replayed {n} rows from the cybergraph");
}

/// A quiet, dim, full-width line: session facts that are part of the record
/// without being part of the conversation.
fn spawn_note_row(world: &mut World, scrollback: Entity, text: String) -> Entity {
    world
        .spawn((
            Text::new(text),
            TextFont {
                font_size: theme::CAPTION,
                ..default()
            },
            TextColor(theme::TEXT_DIM),
            Node {
                margin: UiRect::vertical(Val::Px(2.0)),
                ..default()
            },
            ChildOf(scrollback),
        ))
        .id()
}

/// One attributed row in the record: yours on the left, the machine's on the
/// right. The single place this layout is decided, for live lines and
/// replayed ones alike.
fn spawn_said_row(world: &mut World, scrollback: Entity, who: Speaker, text: String) -> Entity {
    let (justify, colour) = match who {
        Speaker::User => (JustifyContent::FlexStart, theme::TEXT_PRIMARY),
        Speaker::System => (JustifyContent::FlexEnd, theme::ACID_GREEN),
    };
    let row = world
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: justify,
                margin: UiRect::vertical(Val::Px(2.0)),
                ..default()
            },
            ChildOf(scrollback),
        ))
        .id();
    world
        .spawn((
            Text::new(text),
            TextFont {
                font_size: theme::BODY,
                ..default()
            },
            TextColor(colour),
            ChildOf(row),
        ))
        .id()
}

// ── Scroll ────────────────────────────────────────────────────────────────────

fn process_scroll(world: &mut World) {
    // Wheel where there is one, finger where there is not: a phone sends no
    // MouseWheel at all, which is why com could not be scrolled by hand.
    let wheel: f32 = {
        let mut cursor = {
            let Some(state_ref) = world.get_non_send_resource::<TerminalNonSendState>() else {
                return;
            };
            state_ref.wheel_cursor.clone()
        };
        let messages = world.resource::<bevy::ecs::message::Messages<MouseWheel>>();
        let dy: f32 = cursor.read(messages).map(|e| -e.y).sum();
        let state = world
            .get_non_send_resource_mut::<TerminalNonSendState>()
            .unwrap()
            .into_inner();
        state.wheel_cursor = cursor;
        dy * 40.0
    };

    // A single finger dragging up sends the text up: content follows the
    // finger, so the offset moves against it.
    let drag: f32 = {
        let touches = world.resource::<bevy::input::touch::Touches>();
        let live: Vec<&bevy::input::touch::Touch> = touches.iter().collect();
        if live.len() == 1 {
            -live[0].delta().y
        } else {
            0.0
        }
    };

    let delta_y = wheel + drag;
    if delta_y == 0.0 {
        return;
    }

    // Heights in the same units the scroll position is written in.
    //
    // ComputedNode measures in physical pixels; bevy_ui reads ScrollPosition as
    // *logical* ones and multiplies by the scale factor before clamping to the
    // physical overflow. Mixing the two silently pins the view: a logical
    // offset near a physical maximum comes back multiplied past it and clamps
    // to the end, every frame, however far the finger travelled. Touch and
    // wheel deltas are logical already, so logical is what everything here is.
    let (scrollback_h, area_h) = scroll_extent(world);

    let max_scroll = (scrollback_h - area_h).max(0.0);
    let state = world
        .get_non_send_resource_mut::<TerminalNonSendState>()
        .unwrap()
        .into_inner();
    state.scroll_offset = (state.scroll_offset + delta_y).clamp(0.0, max_scroll);
    // Reaching the end re-arms the follow; leaving it hands control back.
    state.stick_to_bottom = state.scroll_offset >= max_scroll - 1.0;
}

/// Content and viewport heights of the scrollback, in logical pixels.
fn scroll_extent(world: &mut World) -> (f32, f32) {
    let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() else {
        return (0.0, 0.0);
    };
    let (sb, sa) = (state.scrollback_entity, state.scroll_area_entity);
    let logical = |e: Entity| -> f32 {
        world
            .get::<ComputedNode>(e)
            .map(|cn| cn.size().y * cn.inverse_scale_factor())
            .unwrap_or(0.0)
    };
    (logical(sb), logical(sa))
}

fn apply_scroll_offset(world: &mut World) {
    let (offset, stick, scroll_area_entity) = {
        let state = world
            .get_non_send_resource::<TerminalNonSendState>()
            .unwrap();
        (
            state.scroll_offset,
            state.stick_to_bottom,
            state.scroll_area_entity,
        )
    };
    let (sb_h, sa_h) = scroll_extent(world);
    let max_scroll = (sb_h - sa_h).max(0.0);

    // Layout runs after this, so max_scroll is one frame behind the newest
    // line; following the tail every frame catches up as the output streams.
    {
        static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let c = sb_h as u32;
        if LAST.swap(c, std::sync::atomic::Ordering::Relaxed) != c {
            debug!(
                "com: content {sb_h:.0} view {sa_h:.0} max_scroll {max_scroll:.0} stick {stick}"
            );
        }
    }
    let target = if stick {
        max_scroll
    } else {
        offset.clamp(0.0, max_scroll)
    };
    {
        let state = world
            .get_non_send_resource_mut::<TerminalNonSendState>()
            .unwrap()
            .into_inner();
        state.scroll_offset = target;
    }
    if let Some(mut sp) = world.get_mut::<ScrollPosition>(scroll_area_entity) {
        sp.y = target;
    }
}

// ── Update ────────────────────────────────────────────────────────────────────

fn terminal_update(world: &mut World) {
    if world
        .get_non_send_resource::<TerminalNonSendState>()
        .is_none()
    {
        setup_terminal(world);
        return;
    }

    run_pending_command(world);
    publish_prompt(world);
    poll_eval_results(world);
    process_scroll(world);
    apply_scroll_offset(world);
}

// ── Teardown ──────────────────────────────────────────────────────────────────

/// Leaving com hides its tree; it is never torn down.
///
/// The tree used to be despawned here while scrollback/prompt/input were
/// detached to survive — which left those three in `bevy_ui`'s taffy tree
/// pointing at nodes the despawn had just removed. The next layout pass then
/// panicked with `invalid SlotMap key used` and took the whole process down.
/// Hiding costs nothing (`Display::None` is skipped by layout) and keeps every
/// entity, and its taffy node, valid.
fn destroy_terminal(world: &mut World) {
    let Some(state) = world.get_non_send_resource::<TerminalNonSendState>() else {
        return;
    };
    let root_entity = state.root_entity;
    set_terminal_visible(world, root_entity, false);
    info!("Com paused (state persisted)");
}

fn set_terminal_visible(world: &mut World, root: Entity, visible: bool) {
    if let Some(mut node) = world.get_mut::<Node>(root) {
        node.display = if visible {
            Display::Flex
        } else {
            Display::None
        };
    }
}

#[cfg(test)]
mod host_tests;
