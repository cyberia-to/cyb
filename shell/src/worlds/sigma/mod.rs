//! Sigma world — Bevy money surface (balance, send, events, sense).
//!
//! Displays the selected network observation and submits payments through the
//! common robot registry. Local book commands remain available in `cy`.

use bevy::prelude::*;
use prysm::theme;

use super::WorldState;
use crate::shell::chrome::{CHROME_BOTTOM_H, CHROME_TOP_H};

pub mod chain;

pub struct SigmaWorldPlugin;

/// Markers for the on-chain money block.
#[derive(Component)]
struct ChainMoneyLabel;
#[derive(Component)]
struct ChainReceiptLabel;
#[derive(Component)]
struct ChainSendBtn;
#[derive(Component)]
struct ChainAddrBtn;

#[derive(Component)]
struct SigmaRoot;

impl Plugin for SigmaWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<chain::ChainMoney>();
        app.add_systems(
            OnEnter(WorldState::Sigma),
            (setup_sigma, refresh_chain_on_enter),
        )
        .add_systems(
            Update,
            (handle_chain_buttons, refresh_chain_labels, refresh_attachments).run_if(in_state(WorldState::Sigma)),
        )
        // The balance poll runs in EVERY world: sigma and the body's
        // zheng card read the same ChainMoney, so the money is one
        // number everywhere — coherent by construction.
        .add_systems(Update, poll_chain);
    }
}

fn setup_sigma(
    mut commands: Commands,
    registry: Res<super::identity::RobotRegistry>,
    destination: Option<Res<prysm::navigation::ActiveDestination>>,
    mut worlds: Query<(&crate::worlds::WorldUi, &mut Visibility)>,
) {
    if crate::worlds::reveal_world(WorldState::Sigma, &mut worlds) {
        return;
    }
    let top = CHROME_TOP_H + 12.0;
    let bottom = CHROME_BOTTOM_H + 12.0;
    commands
        .spawn((
            SigmaRoot,
            crate::worlds::WorldUi(WorldState::Sigma),
            crate::shell::chrome::ContentRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(16.0),
                right: Val::Px(16.0),
                top: Val::Px(top),
                bottom: Val::Px(bottom),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(12.0),
                padding: UiRect::all(Val::Px(16.0)),
                // The root's bottom edge is the chrome's top edge, so clipping
                // here is what makes the page pass under the bars instead of
                // drawing over them.
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::DARK_BASE),
        ))
        .with_children(|root| {
            root.spawn((
                Text::new("sigma / money"),
                TextFont {
                    font_size: 22.0,
                    ..default()
                },
                TextColor(Color::srgb(0.7, 0.95, 0.8)),
            ));

            root.spawn((
                AttachmentSummary,
                Text::new(attachment_summary(&registry, destination.as_deref())),
                TextFont { font_size: 12.0, ..default() },
                TextColor(theme::TEXT_PRIMARY),
            ));

            // ── the chain: earned by proving, spendable now ────────────
            root.spawn((
                Text::new("on the chain (pussy) - earned by proven work"),
                TextFont {
                    font_size: 13.0,
                    ..default()
                },
                TextColor(Color::srgb(0.55, 0.6, 0.65)),
            ));
            root.spawn((
                ChainMoneyLabel,
                Text::new("querying the chain..."),
                TextFont {
                    font_size: 28.0,
                    ..default()
                },
                TextColor(Color::srgb(0.4, 0.95, 0.6)),
            ));
            root.spawn((
                ChainReceiptLabel,
                Text::new(""),
                TextFont {
                    font_size: 13.0,
                    ..default()
                },
                TextColor(Color::srgb(0.55, 0.6, 0.65)),
            ));
            // One lever: send. It folds the commander into a pay form
            // (recipient + amount). Everything else is automatic — the
            // balance polls itself, every pay finalizes in its own block.
            root.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    ChainSendBtn,
                    Button,
                    Node {
                        padding: UiRect::axes(Val::Px(22.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(theme::DARK_BASE),
                    BorderColor::all(Color::srgb(0.2, 0.5, 0.35)),
                ))
                .with_children(|inner| {
                    inner.spawn((
                        Text::new("send"),
                        TextFont {
                            font_size: 14.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.8, 0.9, 0.85)),
                    ));
                });
                row.spawn((
                    ChainAddrBtn,
                    Button,
                    Node {
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(theme::DARK_BASE),
                    BorderColor::all(theme::BORDER),
                ))
                .with_children(|inner| {
                    inner.spawn((
                        Text::new("receive"),
                        TextFont {
                            font_size: 14.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.6, 0.65, 0.7)),
                    ));
                });
            });

            // No event list here. Everything this page does is said in com,
            // where it can be scrolled back through; repeating the last twelve
            // lines beside the buttons was two records and one of them always
            // stale. What is left on the page is the state — balance, tip —
            // and what just happened arrives as a notice under the address bar.
        });
}

/// Entering sigma asks the chain; the answer lands via the shared slot.
/// Defensive on purpose: with `CYB_WORLD=sigma` the initial OnEnter can
/// fire while plugins are still assembling, before body's resources
/// exist. Missing pieces mean "ask later", never a panic.
fn refresh_chain_on_enter(
    money: Option<Res<chain::ChainMoney>>,
    hub: Option<Res<crate::worlds::body::BodyLinkHub>>,
    who: Option<Res<crate::worlds::identity::Identity>>,
) {
    let (Some(money), Some(hub), Some(who)) = (money, hub, who) else {
        return;
    };
    match chain::chain_endpoint(&hub.0, &who) {
        Ok(endpoint) => money.refresh(endpoint, (*who).clone()),
        Err(e) => money.unavailable(&who, e),
    }
}

fn handle_chain_buttons(
    sends: Query<&Interaction, (Changed<Interaction>, With<ChainSendBtn>)>,
    addrs: Query<&Interaction, (Changed<Interaction>, With<ChainAddrBtn>)>,
    chrome: Option<ResMut<crate::shell::chrome::ChromeState>>,
    who: Option<Res<crate::worlds::identity::Identity>>,
    notice: Option<ResMut<crate::worlds::Notice>>,
) {
    let send = sends.iter().any(|i| *i == Interaction::Pressed);
    let addr = addrs.iter().any(|i| *i == Interaction::Pressed);
    if !send && !addr {
        return;
    }
    if send {
        // The commander folds into the pay form: recipient, then amount.
        if let Some(mut chrome) = chrome {
            chrome.pay = Some(crate::shell::chrome::PayDraft::default());
            chrome.focused = true;
        }
    } else if let (Some(who), Some(mut notice)) = (who, notice) {
        let hex = chain::neuron_hex(&who);
        match crate::shell::clipboard::write_clipboard(&hex) {
            Ok(()) => notice.show("address copied - share it to receive"),
            Err(e) => notice.show(format!("clipboard: {e}")),
        }
    }
}

/// Repaint the chain block when the slot moves.
fn refresh_chain_labels(
    money: Option<Res<chain::ChainMoney>>,
    mut seen: Local<u64>,
    mut balance_q: Query<&mut Text, (With<ChainMoneyLabel>, Without<ChainReceiptLabel>)>,
    mut receipt_q: Query<&mut Text, (With<ChainReceiptLabel>, Without<ChainMoneyLabel>)>,
) {
    let Some(money) = money else { return };
    let s = money.snapshot();
    if s.version == *seen {
        return;
    }
    *seen = s.version;
    for mut t in &mut balance_q {
        **t = if s.busy && s.balance == 0 {
            "querying the chain...".into()
        } else {
            format!("{} PUSSY", s.balance)
        };
    }
    for mut t in &mut receipt_q {
        **t = if !s.error.is_empty() {
            format!("! {}", s.error)
        } else {
            s.receipt.clone()
        };
    }
}

/// While sigma is open the balance stays live: a poll every 15s, and the
/// FIRST poll fires immediately — which also covers the boot-into-sigma
/// case where OnEnter ran before body's resources existed.
fn poll_chain(
    time: Res<Time>,
    mut wait: Local<Option<f32>>,
    money: Option<Res<chain::ChainMoney>>,
    hub: Option<Res<crate::worlds::body::BodyLinkHub>>,
    who: Option<Res<crate::worlds::identity::Identity>>,
) {
    let due = match wait.as_mut() {
        None => {
            *wait = Some(0.0);
            true
        }
        Some(w) => {
            *w += time.delta_secs();
            if *w >= 15.0 {
                *w = 0.0;
                true
            } else {
                false
            }
        }
    };
    if !due {
        return;
    }
    let (Some(money), Some(hub), Some(who)) = (money, hub, who) else {
        return;
    };
    if money.snapshot().busy {
        return;
    }
    match chain::chain_endpoint(&hub.0, &who) {
        Ok(endpoint) => money.refresh(endpoint, (*who).clone()),
        Err(e) => money.unavailable(&who, e),
    }
}

#[derive(Component)]
struct AttachmentSummary;
fn attachment_summary(registry: &super::identity::RobotRegistry, destination: Option<&prysm::navigation::ActiveDestination>) -> String {
    let robot = match registry.0.robot() { Ok(robot) => robot, Err(e) => return format!("attachments unavailable: {e}") };
    let mut lines = vec![format!("{} / {} attachments", robot.name, robot.attachments.len())];
    if let Some(route)=destination.and_then(|d|d.0.as_ref()) {
        if matches!(route.destination,prysm::navigation::Destination::Neuron(_)|prysm::navigation::Destination::Prog{..}) {
            lines.push(format!("inspecting {}",route.uri().unwrap_or_else(|e|e.to_string())));
        }
    }
    for a in robot.attachments.iter().take(8) {
        let subject = match &a.binding.subject {
            cyb_core::robot::SubjectRef::Native(id) => super::identity::hex(id)[..12].to_owned(),
            cyb_core::robot::SubjectRef::Foreign { domain, address } => format!("{domain}:{}", String::from_utf8_lossy(address)),
        };
        let network = match &a.binding.network {
            cyb_core::robot::NetworkRef::Native(id) => super::identity::hex(id)[..12].to_owned(),
            cyb_core::robot::NetworkRef::Foreign { domain, network } => format!("{domain}:{}", String::from_utf8_lossy(network)),
        };
        lines.push(format!("{} {} / {subject} / {network} / {:?} {:?} / {}",
            if robot.selected == Some(a.id) { "*" } else { " " },
            &super::identity::hex(&a.id)[..8], a.binding.access, a.binding.state, a.devices.join(", ")));
    }
    lines.push(if robot.attachments.len() > 8 { "first 8 shown; `neuron` lists all attachments" } else {
        "`neuron use ID` selects; `neuron` lists attachment commands"
    }.into());
    lines.join("\n")
}
fn refresh_attachments(registry: Res<super::identity::RobotRegistry>, destination: Option<Res<prysm::navigation::ActiveDestination>>, mut labels: Query<&mut Text, With<AttachmentSummary>>) {
    if !registry.is_changed() && !destination.as_ref().is_some_and(|d|d.is_changed()) { return; }
    let text = attachment_summary(&registry, destination.as_deref());
    for mut label in &mut labels { **label = text.clone(); }
}
