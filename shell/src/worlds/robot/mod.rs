//! Robot view: local name and attachment configuration, without a root signer.
//! Historical `cell://landing` resolves to this view through the typed URI
//! adapter. Opening a page never loads a program or creates a subject.

use bevy::prelude::*;
use prysm::theme;

use super::WorldState;
use crate::shell::chrome::{CHROME_BOTTOM_H, CHROME_TOP_H};

const G: f32 = theme::G;

pub struct RobotWorldPlugin;

/// Root of the rendered page. Despawned (recursively) on world exit.
#[derive(Component)]
struct RobotPage;
#[derive(Component)]
struct RobotName;

impl Plugin for RobotWorldPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(WorldState::Robot), setup_robot)
            .add_systems(Update, refresh_name);
    }
}

// ── world lifecycle ───────────────────────────────────────────────────────────

fn setup_robot(
    mut commands: Commands,
    registry: Res<super::identity::RobotRegistry>,
    mut worlds: Query<(&crate::worlds::WorldUi, &mut Visibility)>,
) {
    if crate::worlds::reveal_world(WorldState::Robot, &mut worlds) {
        return;
    }
    // The whole page is six lines, centered on both axes. Nothing else:
    // the being introduces itself, and the commander below hints at the
    // one thing worth doing here — giving it a name.
    let root = commands
        .spawn((
            RobotPage,
            crate::worlds::WorldUi(WorldState::Robot),
            crate::shell::chrome::ContentRoot,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(CHROME_TOP_H),
                bottom: Val::Px(CHROME_BOTTOM_H),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(G * 1.5),
                ..default()
            },
            BackgroundColor(theme::DARK_BASE),
        ))
        .id();

    let line = |commands: &mut Commands, text: String, size: f32, color: Color| {
        commands.spawn((
            Text::new(text),
            TextFont {
                font_size: size,
                ..default()
            },
            TextColor(color),
            ChildOf(root),
        ));
    };

    commands.spawn((
        Text::new(format!("I am {}", registry.0.robot().expect("robot registry readable").name)),
        TextFont { font_size: theme::H1, ..default() },
        TextColor(theme::TEXT_PRIMARY), RobotName, ChildOf(root),
    ));
    line(
        &mut commands,
        "A digital being that works for you".into(),
        theme::H3,
        theme::TEXT_PRIMARY,
    );
    line(
        &mut commands,
        "Thinks how you think".into(),
        theme::H3,
        theme::TEXT_PRIMARY,
    );
    line(
        &mut commands,
        "Earns while you sleep".into(),
        theme::H3,
        theme::TEXT_PRIMARY,
    );
    line(
        &mut commands,
        "Remembers what you forget".into(),
        theme::H3,
        theme::TEXT_PRIMARY,
    );
    line(
        &mut commands,
        "Yours forever".into(),
        theme::H3,
        theme::ACID_GREEN,
    );
}

fn refresh_name(registry: Res<super::identity::RobotRegistry>, mut labels: Query<&mut Text, With<RobotName>>) {
    if !registry.is_changed() { return; }
    match registry.0.robot() {
        Ok(robot) => { for mut label in &mut labels { **label = format!("I am {}", robot.name); } }
        Err(e) => warn!("robot name: {e}"),
    }
}
