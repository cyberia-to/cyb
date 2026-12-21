//! cy — the terminal face of a cyb.  (`cyb` is the GUI; `cy` is the CLI.)
//!
//!   cy                         the `cyb›` REPL (interactive)
//!   cy link cat dog            one-shot
//!   cy query                   one-shot query
//!   cy bind <claim>            record a verified mudra migration claim
//!   cy pull <peer.log>         absorb a peer's signals (file anti-entropy)
//!
//! Both modes drive a `cyb_core::GraphSession`. The REPL is just the interactive mode.
//! Cybergraph owns history in the shared BBG store. Exported tape frames are
//! portable snapshots; pulling one validates and observes its original signals.
//! Live transport (radio/QUIC) plugs in above this on the same frames.

use cyb_core::{GraphSession, MoneyEvent, MoneyWallet, Signal, money_to_sense};
mod registry;
mod tasks;
mod notes;
use inf_value::Value;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;

// ── color ─────────────────────────────────────────────────────────────────
// ANSI only when stdout is a terminal — piped output stays clean.

fn tty() -> bool {
    io::stdout().is_terminal()
}

/// Wrap `s` in an SGR code (e.g. "36" for cyan), or return it bare off-tty.
fn paint(code: &str, s: &str) -> String {
    if tty() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

fn dim(s: &str) -> String {
    paint("90", s)
}
fn cyan(s: &str) -> String {
    paint("36", s)
}
fn green(s: &str) -> String {
    paint("32", s)
}
fn yellow(s: &str) -> String {
    paint("33", s)
}
fn bold(s: &str) -> String {
    paint("1", s)
}
fn red(s: &str) -> String {
    paint("31", s)
}

/// The rainbow ANSI-Shadow wordmark — printed only on a terminal.
const LOGO: &str = "\
\x1b[31m ██████╗██╗   ██╗██████╗ \x1b[0m
\x1b[33m██╔════╝╚██╗ ██╔╝██╔══██╗\x1b[0m
\x1b[32m██║      ╚████╔╝ ██████╔╝\x1b[0m
\x1b[36m██║       ╚██╔╝  ██╔══██╗\x1b[0m
\x1b[34m╚██████╗   ██║   ██████╔╝\x1b[0m
\x1b[35m ╚═════╝   ╚═╝   ╚═════╝ \x1b[0m";

/// Banner: wordmark + tagline + the field/graph parameters, hemera-style.
fn banner() -> String {
    if !tty() {
        return String::new();
    }
    format!(
        "{LOGO}\n{tag}\n{params}\n",
        tag = paint("37", "    an immortal robot"),
        params = dim("\n    Goldilocks field · p = 2^64 - 2^32 + 1\n    \
             cyberlink graph · per-neuron signal chains\n    \
             event-sourced · never forgets · converges to φ*\n"),
    )
}

// ── rendering ───────────────────────────────────────────────────────────────

/// A readable particle from a label: its bytes, padded to 32.
fn pid(label: &str) -> [u8; 32] {
    let mut p = [0u8; 32];
    let b = label.as_bytes();
    let n = b.len().min(32);
    p[..n].copy_from_slice(&b[..n]);
    p
}

/// Render a particle id: the label if it's printable-ascii-padded, else a
/// short hash prefix.
fn particle(h: &[u8; 32]) -> String {
    let end = h.iter().position(|&b| b == 0).unwrap_or(32);
    if end > 0 && h[..end].iter().all(u8::is_ascii_graphic) && h[end..].iter().all(|&b| b == 0) {
        String::from_utf8_lossy(&h[..end]).into_owned()
    } else {
        let hex: String = h[..3].iter().map(|b| format!("{b:02x}")).collect();
        format!("{hex}…")
    }
}

/// Render one query cell to a plain string (no color).
fn cell_str(v: &Value) -> String {
    match v {
        Value::Hash(h) => particle(h),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Word(w) => w.to_string(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Null => "·".into(),
        other => format!("{other:?}"),
    }
}

/// Print a query result as an aligned, colored table.
fn print_table(cols: &[String], rows: &[Vec<Value>]) {
    // rendered cell text, per column, to size the columns
    let ncol = cols.len();
    let mut width: Vec<usize> = cols.iter().map(|c| c.chars().count()).collect();
    let text: Vec<Vec<String>> = rows
        .iter()
        .map(|r| r.iter().map(cell_str).collect::<Vec<_>>())
        .collect();
    for row in &text {
        for (i, cell) in row.iter().enumerate().take(ncol) {
            width[i] = width[i].max(cell.chars().count());
        }
    }

    // header
    let header: String = cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{:<w$}", c, w = width[i]))
        .collect::<Vec<_>>()
        .join("  ");
    println!("  {}", dim(&header));

    // rows — first column (the particle) cyan, numbers yellow
    for (row, vals) in text.iter().zip(rows) {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .take(ncol)
            .map(|(i, cell)| {
                let padded = format!("{:<w$}", cell, w = width[i]);
                match (i, vals.get(i)) {
                    (0, _) => cyan(&padded),
                    (_, Some(Value::Int(_))) => yellow(&padded),
                    _ => padded,
                }
            })
            .collect();
        println!("  {}", cells.join("  "));
    }
    if rows.is_empty() {
        println!("  {}", dim("(empty)"));
    }
}

fn help() {
    let rows = [
        ("id", "selected native neuron and address"),
        ("task [--attachment ID] ask TEXT | list | show ID | run ID", "durable Soma work; task help lists controls and schedules"),
        ("notes status | import FILE | spend ID TO AMOUNT | reconcile REQUEST", "encrypted local wallet notes; captured native attachment"),
        ("neuron [list | create NAME | attach FILE | use ID]", "manage robot attachments; neuron list shows all commands"),
        ("neuron name NAME", "name the robot without creating an identity"),
        ("neuron-runtime [args…]", "standalone neuron executable; install with cy install neuron-runtime"),
        ("identity create [file]", "explicitly create a native key; never overwrite"),
        ("link <a> <b>", "assert a cyberlink a → b"),
        ("bind <claim>", "record a verified mudra migration claim"),
        ("fund <token> <amt>", "seed balance for tests (genesis)"),
        ("balance [token]", "show balance (default token CYB)"),
        ("send <to> <token> <amt>", "pay from the local book with evidence"),
        (
            "earn <a> <b> [amt]",
            "link a→b + settle Shapley reward (clock B)",
        ),
        ("events", "drain money events (sigma feed)"),
        ("sense", "money events as sense NOTIFY"),
        ("finalize", "advance block height (mature settle rewards)"),
        ("query [inf]", "the graph's nodes (or run a raw inf script)"),
        ("axons", "the graph's edges: from → to, with weight"),
        (
            "log",
            "the signal log — the event history state derives from",
        ),
        (
            "pull <path>",
            "absorb a peer's signal log (file anti-entropy)",
        ),
        ("state", "nodes, axons, and signals in the graph session"),
        (
            "tools",
            "the cyber toolset (hemera, nox, …) — run any by name",
        ),
        (
            "install <t…>",
            "build tools from the registry onto PATH (--all)",
        ),
        ("help · quit", "this · leave"),
    ];
    let w = rows.iter().map(|(c, _)| c.len()).max().unwrap_or(0);
    println!("{}", dim("commands"));
    for (cmd, desc) in rows {
        println!("  {}   {}", bold(&format!("{cmd:<w$}")), dim(desc));
    }
    let sep = dim(" · ");
    println!(
        "\n  {}\n    {}",
        dim("one-shot"),
        [
            green("cy link cat dog"),
            green("cy bind <claim>"),
            green("cy axons"),
            green("cy log")
        ]
        .join(&sep),
    );
}

/// Print the signal log — the event history the graph state is derived from.
/// Each signal shows its particle, the neuron that headed it, its chain step,
/// and the cyberlinks it carries. This is the source of truth; `query` reads
/// the state these signals produce.
fn show_log(session: &GraphSession) {
    let sigs = session.signals();
    if sigs.is_empty() {
        println!("  {}", dim("(no signals yet)"));
        return;
    }
    for s in &sigs {
        let sh: String = s.hash()[..3].iter().map(|b| format!("{b:02x}")).collect();
        print_signal(s, &sh);
    }
    println!("  {}", dim(&format!("{} signal(s)", sigs.len())));
}

/// One signal header + its cyberlinks.
fn print_signal(s: &Signal, short_hash: &str) {
    println!(
        "  {} {}  {} {}  {} {}",
        dim("signal"),
        yellow(&format!("{short_hash}…")),
        dim("neuron"),
        cyan(&particle(&s.neuron)),
        dim("step"),
        yellow(&s.step.to_string()),
    );
    for l in &s.links {
        println!(
            "    {} {} {}",
            cyan(&particle(&l.from)),
            dim("→"),
            cyan(&particle(&l.to))
        );
    }
}

/// The graph's nodes: linked particles and their energy. A node's `particle`
/// column is a readable label when it was linked from one, else a short hash.
fn show_nodes(session: &GraphSession) {
    let nodes = session.nodes();
    if nodes.is_empty() {
        println!("  {}", dim("(no nodes yet)"));
        return;
    }
    let labels: Vec<String> = nodes.iter().map(|(p, _)| particle(p)).collect();
    let w = labels
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0)
        .max(8);
    println!(
        "  {}  {}",
        dim(&format!("{:<w$}", "particle")),
        dim("energy")
    );
    for ((_, e), label) in nodes.iter().zip(&labels) {
        println!(
            "  {}  {}",
            cyan(&format!("{label:<w$}")),
            yellow(&e.to_string())
        );
    }
}

/// The graph's axons (edges): `from → to` with the pair's accumulated weight.
fn show_axons(session: &GraphSession) {
    let axons = session.axons();
    if axons.is_empty() {
        println!("  {}", dim("(no axons yet)"));
        return;
    }
    for (from, to, weight) in &axons {
        println!(
            "  {} {} {}  {}",
            cyan(&particle(from)),
            dim("→"),
            cyan(&particle(to)),
            dim(&format!("weight {weight}")),
        );
    }
    println!("  {}", dim(&format!("{} axon(s)", axons.len())));
}

// ── the cyber toolset ────────────────────────────────────────────────────────
// The registry (tools.toml, embedded) is the single source of truth: `cy tools`
// lists it, `cy install` builds it, and `cy <name>` dispatches only to it.

#[derive(serde::Deserialize)]
struct Registry {
    tool: Vec<Tool>,
}

/// One entry in the toolset registry.
#[derive(serde::Deserialize)]
struct Tool {
    /// the command name — and the symlink placed on PATH
    name: String,
    /// build directory under `$CYBER_ROOT`
    dir: String,
    /// cargo package for `-p` (a single-crate directory omits it)
    pkg: Option<String>,
    /// built binary name; defaults to `name` when they match
    bin: Option<String>,
    /// short name; also resolves and is linked onto PATH (e.g. `cg` → cybergraph)
    alias: Option<String>,
    /// one-line description
    desc: String,
}

impl Tool {
    /// The built binary's file name.
    fn bin(&self) -> &str {
        self.bin.as_deref().unwrap_or(&self.name)
    }
}

/// The registry, embedded at build time and parsed once.
fn registry() -> &'static [Tool] {
    static REG: std::sync::OnceLock<Vec<Tool>> = std::sync::OnceLock::new();
    REG.get_or_init(|| {
        toml::from_str::<Registry>(include_str!("../tools.toml"))
            .expect("tools.toml is malformed")
            .tool
    })
}

/// The registered tool of this name, if any. This is the dispatch boundary —
/// only names in the registry run, so `cy ls` is unknown, not `/bin/ls`.
fn tool(name: &str) -> Option<&'static Tool> {
    registry()
        .iter()
        .find(|t| t.name == name || t.alias.as_deref() == Some(name))
}

/// The cyber source root that holds every tool's repo (`$CYBER_ROOT` or `~/cyber`).
fn cyber_root() -> std::path::PathBuf {
    if let Some(r) = std::env::var_os("CYBER_ROOT") {
        return std::path::PathBuf::from(r);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("cyber")
}

/// Where installed tools are symlinked (on PATH).
fn bin_dir() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join(".cargo").join("bin")
}

/// Split a command tail into arguments, honoring single and double quotes so a
/// quoted value with spaces (e.g. an inf query script) stays one argument.
fn split_args(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut open = false; // are we mid-token?
    let (mut in_single, mut in_double) = (false, false);
    for c in s.chars() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if open {
                    args.push(std::mem::take(&mut cur));
                    open = false;
                }
                continue;
            }
            c => cur.push(c),
        }
        open = true;
    }
    if open {
        args.push(cur);
    }
    args
}

/// cy's own builtin verbs — everything else is dispatched to a sibling tool.
const BUILTINS: &[&str] = &[
    "id", "whoami", "link", "query", "axons", "edges", "pull", "bind", "log", "state", "tools",
    "deps", "install", "fund", "balance", "send", "earn", "events", "sense", "finalize", "help",
    "?", "quit", "exit", "q", "", "neuron", "identity", "task", "notes",
];

fn is_builtin(cmd: &str) -> bool {
    BUILTINS.contains(&cmd)
}

/// Run a registered tool with an already-split argument list (one-shot: argv is
/// passed verbatim, so quoting is preserved). Callers gate on [`tool`] first, so
/// a `NotFound` here always means "registered but not installed".
fn dispatch_argv(name: &str, args: &[String]) -> i32 {
    match std::process::Command::new(name).args(args).status() {
        Ok(status) => {
            if let Some(code) = status.code() {
                return code;
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                return 128 + status.signal().unwrap_or(1);
            }
            #[cfg(not(unix))]
            1
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "  {} not installed — {}",
                bold(name),
                green(&format!("cy install {name}"))
            );
            127
        }
        Err(e) => {
            eprintln!("  {}: {name}: {e}", paint("31", "error"));
            126
        }
    }
}

/// Dispatch from the REPL, where the quoted tail must be re-split.
fn dispatch(name: &str, rest: &str) {
    let code = dispatch_argv(name, &split_args(rest));
    if code != 0 {
        eprintln!("{name}: exited with status {code}");
    }
}

/// List the toolset from the registry, each with its install status.
fn show_tools() {
    println!(
        "{}",
        dim("the cyber toolset — `cy <name> …` runs one · `cy install --all` builds them")
    );
    for t in registry() {
        let link = bin_dir().join(&t.name);
        let (mark, note) = if std::fs::metadata(&link).is_ok() {
            (green("●"), "") // link resolves to a real binary
        } else if std::fs::symlink_metadata(&link).is_ok() {
            (yellow("⚠"), " — stale, run `cy install`") // link exists, target gone
        } else {
            (dim("○"), "") // not installed
        };
        let alias = t
            .alias
            .as_deref()
            .map(|a| format!("  {}", dim(&format!("({a})"))))
            .unwrap_or_default();
        println!(
            "  {} {}  {}{}{}",
            mark,
            bold(&format!("{:<10}", t.name)),
            dim(&t.desc),
            alias,
            dim(note)
        );
    }
}

/// `cy install [name…|--all]` — build tools from the registry and link them onto
/// PATH. This is the whole install mechanism; there is no external script.
fn cmd_install(names: &[String]) -> bool {
    let all = names.is_empty() || names.iter().any(|n| n == "--all" || n == "all");
    if let Some(name) = names.iter().find(|name| {
        !matches!(name.as_str(), "--all" | "all") && tool(name).is_none()
    }) {
        eprintln!("{name}: not a registered tool (see `cy tools`)");
        return false;
    }
    let targets: Vec<&Tool> = if all {
        registry().iter().collect()
    } else {
        names.iter().map(|name| tool(name).expect("validated tool")).collect()
    };
    if targets.is_empty() {
        return false;
    }
    let root = cyber_root();
    let _ = std::fs::create_dir_all(bin_dir());
    let (mut ok, mut fail) = (0u32, 0u32);
    for t in targets {
        if install_one(t, &root) {
            ok += 1;
        } else {
            fail += 1;
        }
    }
    let tail = if fail > 0 {
        red(&format!(", {fail} failed"))
    } else {
        String::new()
    };
    println!("  {} {ok} installed{tail}", green("✓"));
    fail == 0
}

/// Build one tool in release and symlink it onto PATH. Cargo output streams so
/// the build is visible. `$CYBER_ROOT/<dir>` is the workspace; the binary lands
/// at `<dir>/target/release/<bin>`.
fn install_one(t: &Tool, root: &Path) -> bool {
    println!("  {} {}", dim("building"), bold(&t.name));
    let mut cargo = std::process::Command::new("cargo");
    cargo
        .arg("build")
        .arg("--release")
        .current_dir(root.join(&t.dir))
        .env("RUSTC_BOOTSTRAP", "1"); // the workspace pulls crates needing nightly features
    // `pkg` may name several packages (space-separated) — a group like strata
    // builds its dispatcher and every algebra CLI in one invocation.
    if let Some(pkg) = &t.pkg {
        for p in pkg.split_whitespace() {
            cargo.arg("-p").arg(p);
        }
    }
    if !cargo.status().map(|s| s.success()).unwrap_or(false) {
        println!("  {} {} — build failed", red("✗"), bold(&t.name));
        return false;
    }
    let target = root.join(&t.dir).join("target/release").join(t.bin());
    if !target.is_file() {
        eprintln!("{}: build did not produce {}", t.name, target.display());
        return false;
    }
    // link the name, and its short alias (if any), onto PATH — both point at the
    // one binary, so `cy neural` / `cy neu` and the standalone commands all work.
    if !link_bin(&target, &t.name) {
        return false;
    }
    if let Some(alias) = &t.alias {
        if !link_bin(&target, alias) {
            return false;
        }
    }
    true
}

/// Symlink `<bin_dir>/<name>` → `target`, replacing any prior link. Reports the link.
fn link_bin(target: &Path, name: &str) -> bool {
    let link = bin_dir().join(name);
    let _ = std::fs::remove_file(&link);
    match std::os::unix::fs::symlink(target, &link) {
        Ok(()) => {
            println!(
                "  {} {} {} {}",
                green("●"),
                bold(name),
                dim("→"),
                dim(&link.display().to_string())
            );
            true
        }
        Err(e) => {
            println!("  {}: link {}: {e}", red("error"), name);
            false
        }
    }
}

// ── commands ────────────────────────────────────────────────────────────────

/// Absorb a peer's durable log — its concatenated signal frames — into this
/// session. The grow-only graph converges to the union; re-pulling is a no-op.
fn pull(session: &mut GraphSession, peer: &Path) {
    match std::fs::File::open(peer) {
        Ok(mut f) => {
            let mut bytes = Vec::new();
            if f.read_to_end(&mut bytes).is_ok() {
                let n = match session.absorb(&bytes) {
                    Ok(n) => n,
                    Err(e) => {
                        eprintln!("graph import failed: {e}");
                        return;
                    }
                };
                let tag = if n == 0 {
                    dim("already in sync")
                } else {
                    green(&format!("+{n} new"))
                };
                println!("  {} {}  {}", dim("pull"), peer.display(), tag);
            } else {
                println!(
                    "  {}: could not read {}",
                    paint("31", "error"),
                    peer.display()
                );
            }
        }
        Err(e) => println!("  {}: {} — {e}", paint("31", "error"), peer.display()),
    }
}

/// Observe a verified legacy claim under the selected controlled author.
fn bind(session: &mut GraphSession, id: &Id, claim_str: &str) -> Result<(),String> {
    let claim=mudra::Claim::decode(claim_str).ok_or("malformed claim (expected address pubkey neuron signature)")?;
    if !mudra::claim::verify(&claim,mudra::cosmos::PUSSY) {return Err("claim does not verify".into());}
    // This is the retained legacy address particle alias, not a SubjectRef.
    let mut legacy=[0;32];legacy[..20].copy_from_slice(&mudra::cosmos::account_id(&claim.pubkey));
    session.text_archive().remember(cyb_core::robot::host::nonce()?,claim_str,None).map_err(|e|format!("claim provenance: {e:?}"))?;
    let claim_particle=cyb_core::robot::host::text_id(claim_str.as_bytes());
    let sig=id.cast(session,[(legacy,claim.neuron,1),(claim_particle,claim.neuron,1)])?;
    println!("verified claim {} → {} observed by {}; signal {}",claim.address,particle(&claim.neuron),particle(&id.neuron),hex3(&sig));
    Ok(())
}

fn print_money_event(e: &MoneyEvent) {
    match e {
        MoneyEvent::TransferOut {
            to,
            amount,
            token,
            signal,
            ..
        } => println!(
            "  {} {} {} {}  {}",
            yellow("out"),
            cyan(&particle(to)),
            yellow(&amount.to_string()),
            dim(&particle(token)),
            dim(&format!("sig {}", &hex3(signal))),
        ),
        MoneyEvent::TransferIn {
            from,
            amount,
            token,
            signal,
            ..
        } => println!(
            "  {} {} {} {}  {}",
            green("in"),
            cyan(&particle(from)),
            yellow(&amount.to_string()),
            dim(&particle(token)),
            dim(&format!("sig {}", &hex3(signal))),
        ),
        MoneyEvent::RewardCredited {
            amount,
            token,
            reason,
            clock,
            ..
        } => println!(
            "  {} {:?} {} {}  {}",
            green("reward"),
            clock,
            yellow(&amount.to_string()),
            dim(&particle(token)),
            dim(&format!("reason {}", &hex3(reason))),
        ),
        MoneyEvent::Finalized { signal, .. } => {
            println!(
                "  {} {}",
                green("final"),
                dim(&format!("sig {}", &hex3(signal)))
            );
        }
        MoneyEvent::TipAdvanced { height, grade4, .. } => println!(
            "  {} h={} grade4={}",
            dim("tip"),
            yellow(&height.to_string()),
            if *grade4 { green("yes") } else { red("no") }
        ),
        MoneyEvent::BalanceUpdated {
            amount,
            token,
            tip_height,
            ..
        } => println!(
            "  {} {} {} @h{}",
            dim("bal"),
            yellow(&amount.to_string()),
            dim(&particle(token)),
            tip_height
        ),
        MoneyEvent::FinalityFailed { reason, .. } => {
            println!("  {} {}", red("fail"), dim(reason));
        }
    }
}

/// Run one command line against the session. Returns false to stop the REPL.
fn exec(session: &mut GraphSession, wallet: &mut MoneyWallet, id: &Id, line: &str) -> Result<bool,String> {
    let verb=line.split_whitespace().next().unwrap_or("");
    if !matches!(verb,"fund"|"send"|"earn"|"finalize") { return exec_inner(session,wallet,id,line); }
    if wallet.neuron!=id.neuron { return Err("wallet differs from captured subject".into()); }
    let key=id.key.as_ref().ok_or("selected attachment has no control custody")?;
    let request=cyb_core::robot::host::nonce()?;
    let action=id.registry.admit(request,id.attachment,"wallet/command",line.trim().as_bytes().to_vec())?;
    if action.context.binding_revision!=id.revision {return Err("selected binding changed before wallet admission".into());}
    let result=id.registry.dispatch(&action,key,|_,_|exec_inner(session,wallet,id,line))?;
    if result.is_ok() {id.registry.complete(request,cyb_core::robot::Outcome::Success(b"local wallet command completed".to_vec()))?;}
    result
}

fn exec_inner(session: &mut GraphSession, wallet: &mut MoneyWallet, id: &Id, line: &str) -> Result<bool, String> {
    let mut it = line.trim().splitn(2, ' ');
    match it.next().unwrap_or("") {
        "id" | "whoami" => show_id(id),
        "fund" => {
            let mut ab = it.next().unwrap_or("").split_whitespace();
            match (ab.next(), ab.next()) {
                (Some(tok), Some(amt)) => {
                    let amount: u64 = amt.parse().map_err(|_|"amount must be an unsigned integer")?;
                    wallet.fund_for_test(session, pid(tok), amount).map_err(|e|format!("fund failed: {e:?}"))?;
                    println!(
                        "  {} funded {} {}  tip grade4={}",
                        green("✓"),
                        yellow(&amount.to_string()),
                        cyan(tok),
                        if wallet.grade4() {
                            green("yes")
                        } else {
                            red("no")
                        }
                    );
                }
                _ => return Err("usage: fund <token> <amount>".into()),
            }
        }
        "balance" => {
            let tok = it
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("CYB");
            let token = pid(tok);
            if !wallet.grade4() {
                wallet.sync_tip_local(session);
            }
            match wallet.open_balance(session, &id.neuron, &token) {
                Ok((amt, _)) => println!(
                    "  {} {} {}  {}",
                    dim("balance"),
                    yellow(&amt.to_string()),
                    cyan(tok),
                    dim(&format!("(tip h={})", wallet.tip().height)),
                ),
                Err(e) => return Err(format!("{e:?}")),
            }
        }
        "send" => {
            let mut ab = it.next().unwrap_or("").split_whitespace();
            match (ab.next(), ab.next(), ab.next()) {
                (Some(to), Some(tok), Some(amt)) => {
                    let amount: u64 = amt.parse().map_err(|_|"amount must be an unsigned integer")?;
                    if !wallet.grade4() {
                        wallet.sync_tip_local(session);
                    }
                    match wallet.send(session, pid(to), pid(tok), amount) {
                        Ok((sig, ev)) => {
                            println!(
                                "  {} {} {} {} → {}  {}",
                                green("✓"),
                                yellow(&amount.to_string()),
                                cyan(tok),
                                dim("to"),
                                cyan(to),
                                dim(&format!(
                                    "sig {}… local evidence valid={}",
                                    &hex3(&sig),
                                    ev.verify(wallet.tip())
                                )),
                            );
                        }
                        Err(e) => return Err(format!("{e:?}")),
                    }
                }
                _ => return Err("usage: send <to> <token> <amount>".into()),
            }
        }
        "earn" => {
            // link a→b with stake + live settle → clock-B reward mint
            let mut ab = it.next().unwrap_or("").split_whitespace();
            match (ab.next(), ab.next()) {
                (Some(a), Some(b)) => {
                    let stake: u64 = ab.next().and_then(|s| s.parse().ok()).unwrap_or(8000);
                    if !wallet.grade4() {
                        wallet.sync_tip_local(session);
                    }
                    // seed a tiny base graph so impulse/settle has structure
                    if wallet.pending_claims().is_empty() {
                        use tru::Link;
                        let base = vec![
                            Link::stake(pid("x"), pid("y"), 100),
                            Link::stake(pid("y"), pid("z"), 100),
                            Link::stake(pid("z"), pid("x"), 100),
                        ];
                        wallet.set_reward_base(base);
                    }
                    wallet.reward_token = pid("CYB");
                    wallet.reward_budget = 1000;
                    wallet.use_live_epoch = true;
                    wallet.settle_depth = 1;
                    match wallet.link_and_settle(session, pid(a), pid(b), stake, 1) {
                        Ok((sid, rec, minted)) => {
                            println!(
                                "  {} {} {} {}  stake={}  {}",
                                green("✓"),
                                cyan(a),
                                dim("→"),
                                cyan(b),
                                yellow(&stake.to_string()),
                                dim(&format!("sig {}…", &hex3(&sid))),
                            );
                            println!(
                                "  {} minted {} CYB  epoch={}  receipt {}…",
                                green("reward"),
                                yellow(&minted.to_string()),
                                yellow(&rec.epoch.to_string()),
                                dim(&hex3(&rec.receipt_hash)),
                            );
                            println!(
                                "  {} run `finalize` once to mature clock-B (depth={})",
                                dim("tip"),
                                wallet.settle_depth
                            );
                        }
                        Err(e) => return Err(format!("{e:?}")),
                    }
                }
                _ => return Err("usage: earn <from> <to> [stake]".into()),
            }
        }
        "events" => {
            let ev = wallet.drain_events();
            if ev.is_empty() {
                println!("  {}", dim("(no money events)"));
            } else {
                for e in &ev {
                    print_money_event(e);
                }
            }
        }
        "sense" => {
            let ev = wallet.drain_events();
            let notes = money_to_sense(id.neuron, &ev);
            if notes.is_empty() {
                println!("  {}", dim("(no sense notifications)"));
            } else {
                for n in notes {
                    println!(
                        "  {} {} {} {}  {}",
                        green("notify"),
                        cyan(n.kind),
                        yellow(&n.amount.to_string()),
                        dim(&particle(&n.token)),
                        dim(&format!("reason {}", &hex3(&n.reason))),
                    );
                }
            }
        }
        "finalize" => {
            wallet.finalize_block(session).map_err(|e|format!("finalize failed: {e:?}"))?;
            let ready = wallet.mature_settles();
            println!(
                "  {} block  tip h={} grade4={}",
                green("✓"),
                yellow(&wallet.tip().height.to_string()),
                if wallet.grade4() {
                    green("yes")
                } else {
                    red("no")
                }
            );
            for (tok, amt, reason) in ready {
                println!(
                    "  {} settle mature {} {}  {}",
                    green("reward"),
                    yellow(&amt.to_string()),
                    dim(&particle(&tok)),
                    dim(&format!("reason {}", &hex3(&reason))),
                );
            }
        }
        "link" => {
            let mut ab = it.next().unwrap_or("").split_whitespace();
            match (ab.next(), ab.next()) {
                (Some(a), Some(b)) => match id.cast(session, [(pid(a), pid(b), 1)]) {
                    Ok(sig) => {
                        let s: String = sig[..3].iter().map(|b| format!("{b:02x}")).collect();
                        println!(
                            "  {} {} {} {}  {}",
                            green("✓"),
                            cyan(a),
                            dim("→"),
                            cyan(b),
                            dim(&format!("signal {s}…")),
                        );
                    }
                    Err(e) => return Err(format!("{e:?}")),
                },
                _ => return Err("usage: link <a> <b>".into()),
            }
        }
        "query" => match it.next() {
            // bare `query` = the graph's nodes; `query <inf>` runs a raw inf script
            None => show_nodes(session),
            Some(inf) => match session.query(inf) {
                Ok(out) => print_table(&out.columns, &out.rows),
                Err(e) => return Err(format!("{e:?}")),
            },
        },
        "axons" | "edges" => show_axons(session),
        "pull" => match it.next() {
            Some(path) => pull(session, Path::new(path.trim())),
            None => println!("  {}: pull <peer-log-path>", dim("usage")),
        },
        "bind" => match it.next() {
            Some(claim) => bind(session, id, claim.trim())?,
            None => println!("  {}: bind <claim>   (from `mudra claim …`)", dim("usage")),
        },
        "log" => show_log(session),
        "state" => println!(
            "  {} {} {} {} {} {} {} {}",
            yellow(&session.nodes().len().to_string()),
            dim("nodes"),
            dim("·"),
            yellow(&session.axons().len().to_string()),
            dim("axons"),
            dim("·"),
            yellow(&session.len().to_string()),
            dim("signals"),
        ),
        "tools" | "deps" => show_tools(),
        "install" => {
            if !cmd_install(&split_args(it.next().unwrap_or(""))) {
                return Err("tool installation failed".into());
            }
        }
        "help" | "?" => help(),
        "quit" | "exit" | "q" => return Ok(false),
        "" => {}
        // a registered tool runs; anything else is unknown — cy is not a shell
        other => {
            if tool(other).is_some() {
                dispatch(other, it.next().unwrap_or(""));
            } else {
                println!(
                    "  {}: {other}   {}",
                    dim("unknown"),
                    dim("(try: help · tools)")
                );
            }
        }
    }
    Ok(true)
}

/// Where a cyb keeps its graph by default. `~/cyb` is visible, not
/// dotfile-hidden — nothing about a neuron's own graph needs hiding from
/// its owner.
fn default_path() -> std::path::PathBuf {
    cyb_dir().join("graph.log")
}

fn cyb_dir() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("cyb")
}

/// Captured native attachment. Observation does not require custody.
struct Id {
    neuron:[u8;32], pubkey:Option<[u8;33]>, address:String,
    attachment:[u8;32], revision:u64, network:[u8;32],
    registry:cyb_core::robot::Registry,
    key:Option<std::sync::Arc<cyb_core::robot::VaultKey>>,
}
impl Id {
    fn cast(&self,session:&mut GraphSession,links:impl IntoIterator<Item=([u8;32],[u8;32],u64)>)->Result<[u8;32],String>{
        let key=self.key.as_ref().ok_or("selected attachment is watch-only or custody is unavailable")?;
        self.registry.cast_signal(session,key,self.attachment,self.revision,cyb_core::robot::host::nonce()?,links)
    }
}
fn identity(registry:&cyb_core::robot::Registry)->Result<Id,String>{
    let robot=registry.robot()?;
    let attachment=robot.selected().ok_or("no selected native attachment; use cy neuron")?;
    let neuron=attachment.binding.subject.native().ok_or("selected subject is foreign; native command profile unsupported")?;
    let cyb_core::robot::NetworkRef::Native(network)=attachment.binding.network else {return Err("native command network profile unsupported".into());};
    let mut pubkey=attachment.proof.as_ref().and_then(|p|p.get(5..38)).and_then(|p|p.try_into().ok());
    let key=if attachment.binding.access==cyb_core::robot::Access::Control {
        match attachment.key_ref.as_ref().map(|p|cyb_core::robot::custody::load(Path::new(p))) {
            Some(Ok(key)) if key.handle.subject()==neuron=>{pubkey=Some(key.public);Some(key.handle)},
            Some(Err(e))=>{eprintln!("custody unavailable: {e}");None},
            _=>None,
        }
    }else{None};
    let address=pubkey.and_then(|p|mudra::cosmos::address(&p,mudra::cosmos::PUSSY).ok()).unwrap_or_else(||particle(&neuron));
    Ok(Id{neuron,pubkey,address,network,attachment:attachment.id,revision:attachment.binding.revision,registry:registry.clone(),key})
}

/// Show who this cyb is.
fn show_id(id: &Id) {
    let hx = |b: &[u8]| -> String { b.iter().map(|x| format!("{x:02x}")).collect() };
    println!("  {}  {}", dim("neuron  "), green(&hx(&id.neuron)));
    if let Some(pubkey)=id.pubkey {println!("  {}  {}",dim("pubkey  "),dim(&hx(&pubkey)));} else {println!("  watch-only public identity");}
    println!("  {}  {}", dim("pussy   "), cyan(&id.address));
}

fn restore_wallet(session: &GraphSession, id: &Id) -> Result<MoneyWallet,String> {
    let mut wallet = MoneyWallet::restore(id.neuron,session)
        .map_err(|e|format!("cannot restore wallet: {e:?}"))?
        .with_network(id.network).with_tip_prover();
    wallet.sync_tip_local(session);
    Ok(wallet)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s|s=="notes") {
        if let Err(e)=notes::command(&args[1..]) {eprintln!("notes: {e}");std::process::exit(1);}
        return;
    }
    if args.first().is_some_and(|s|s=="task") {
        if let Err(e)=tasks::command(&args[1..]) {eprintln!("task: {e}");std::process::exit(1);}
        return;
    }
    if args.first().is_some_and(|s|s=="neuron") {
        if let Err(e)=registry::command(&args[1..]) {eprintln!("neuron: {e}");std::process::exit(1);}
        return;
    }
    if args.first().is_some_and(|s| s == "identity") {
        if args.get(1).is_some_and(|s| s == "create") && args.len() <= 3 {
            let path = args.get(2).map(std::path::PathBuf::from).unwrap_or_else(|| cyb_dir().join("mnemonic"));
            match cyb_core::robot::custody::create(&path) {
                Ok(key) => println!("created neuron {} at {}", key.handle.subject().iter().map(|b| format!("{b:02x}")).collect::<String>(), path.display()),
                Err(e) => { eprintln!("{e}"); std::process::exit(1); }
            }
        } else { eprintln!("usage: cy identity create [mnemonic-file]"); std::process::exit(2); }
        return;
    }
    if matches!(args.first().map(String::as_str), Some("help" | "--help" | "-h" | "?")) {
        print!("{}", banner()); help(); return;
    }
    if let Some(first) = args.first() {
        match first.as_str() {
            "tools" | "deps" => { show_tools(); return; }
            "install" => {
                std::process::exit(if cmd_install(&args[1..]) { 0 } else { 1 });
            }
            "quit" | "exit" | "q" => return,
            _ => {}
        }
        if !is_builtin(first) {
            if tool(first).is_some() {
                std::process::exit(dispatch_argv(first, &args[1..]));
            }
            eprintln!("unknown: {first} (try: help · tools)");
            std::process::exit(2);
        }
    }
    if let Some(result)=registry::read_only(&args) {
        if let Err(e)=result {eprintln!("{e}");std::process::exit(1);}
        return;
    }
    let (mut session, registry, host)=registry::open().unwrap_or_else(|e|{eprintln!("{e}");std::process::exit(1)});
    if !args.is_empty() {
        let id = identity(&registry).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
        let mut wallet = restore_wallet(&session, &id).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
        if let Err(e)=exec(&mut session, &mut wallet, &id, &args.join(" ")) {eprintln!("{e}");std::process::exit(1);}
        return;
    }

    let mut wallets = std::collections::HashMap::new();
    let path = default_path();
    // interactive REPL
    print!("{}", banner());
    println!(
        "  {} {}   {}",
        dim(&path.display().to_string()),
        dim("·"),
        dim(&format!(
            "{} · {} nodes · type `help`",
            registry.robot().map(|r|r.name).unwrap_or_else(|e|format!("registry: {e}")),
            session.nodes().len()
        )),
    );
    let prompt = format!("{}{} ", cyan("cyb"), dim("›"));
    let stdin = io::stdin();
    loop {
        print!("{prompt}");
        io::stdout().flush().ok();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            println!();
            break;
        }
        if line.split_whitespace().next()==Some("notes") {
            let parsed=split_args(&line);
            if let Err(e)=notes::in_session(&registry,&host,&parsed[1..]) {eprintln!("notes: {e}");}
            // Private payment uses the same coordinator through its own fresh
            // graph view; refresh this REPL's public projection after any result.
            match GraphSession::from_database(session.database()) {
                Ok(refreshed)=>{session=refreshed;wallets.clear();},
                Err(e)=>{eprintln!("cannot refresh wallet history: {e}");break;}
            }
            continue;
        }
        if line.split_whitespace().next()==Some("task") {
            let parsed=split_args(&line);
            if let Err(e)=tasks::in_session(&registry,&host,&parsed[1..]) {eprintln!("task: {e}");}
            continue;
        }
        if line.split_whitespace().next()==Some("neuron") {
            let parsed=split_args(&line);
            let words:Vec<_>=parsed.iter().skip(1).map(String::as_str).collect();
            match host.execute(&registry,&words) {
                Ok(text) => println!("{text}"),
                Err(e) => eprintln!("{e}"),
            }
            continue;
        }
        if let Some(result)=registry::read_into(&mut session,&split_args(&line)) {
            if let Err(e)=result {eprintln!("{e}");} continue;
        }
        if matches!(line.trim(),"help"|"?"|"tools"|"deps"|"quit"|"exit"|"q") {
            match line.trim(){"help"|"?"=>help(),"tools"|"deps"=>show_tools(),_=>break} continue;
        }
        let parsed = split_args(&line);
        if let Some(first) = parsed.first() {
            if first == "install" {
                cmd_install(&parsed[1..]);
                continue;
            }
            if !is_builtin(first) {
                if tool(first).is_some() {
                    let code = dispatch_argv(first, &parsed[1..]);
                    if code != 0 { eprintln!("{first}: exited with status {code}"); }
                } else {
                    eprintln!("unknown: {first} (try: help · tools)");
                }
                continue;
            }
        } else {
            continue;
        }
        // Resolve the current selection for each command. Keeping an old captured
        // Id after foreign selection must not keep granting fresh default writes.
        let id = match identity(&registry) {
            Ok(id) => id,
            Err(e) => { eprintln!("{e}"); continue; }
        };
        let wallet = match wallets.entry((id.neuron,id.network)) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => match restore_wallet(&session,&id) {
                Ok(wallet) => entry.insert(wallet),
                Err(e) => { eprintln!("{e}"); continue; }
            }
        };
        match exec(&mut session,wallet,&id,&line) {
            Ok(false)=>break,
            Ok(true)=>{},
            Err(e)=>eprintln!("{e}"),
        }
    }
}

/// Short hex prefix of a particle, for one-line display.
fn hex3(b: &[u8]) -> String {
    b[..3].iter().map(|x| format!("{x:02x}")).collect()
}
