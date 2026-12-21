//! vault — the secrets this body carries, sealed under the owner's words.
//!
//! Passwords, private keys, seed phrases, one-time codes, anything the
//! owner would rather the graph never learn. Entries arrive through the
//! commander (`vault add <name> <kind> <secret...>`) on a path that is
//! intercepted BEFORE com's history cast — the raw line is never echoed,
//! never remembered, never linked. The graph does not know the vault has
//! contents; only that the world exists.
//!
//! On the page: tap a row to copy its secret (the clipboard forgets it
//! after 30 seconds), hold `show` to read it, and `otp` entries tick
//! their live six digits the way an authenticator would.

pub mod store;

use std::time::Instant;

use bevy::prelude::*;
use prysm::theme;

use super::{WorldState,identity::Identity};
use zeroize::{Zeroizing,Zeroize};
use crate::shell::chrome::{CHROME_BOTTOM_H, CHROME_TOP_H, ContentRoot};

pub struct VaultWorldPlugin;

/// The unsealed vault while the world is open, plus clipboard bookkeeping.
#[derive(Resource, Default)]
struct VaultView {
    identity: Option<Identity>,
    entries: Vec<store::Entry>,
    /// Row index currently held open by its `show` chip.
    revealed: Option<usize>,
    /// What we put on the clipboard and when — so it can be taken back.
    copied: Option<(Zeroizing<String>, Instant)>,
    error: Option<String>,
}

#[derive(Component)]
struct VaultRoot;
#[derive(Component)]
struct VaultText;

/// Tap the row: the secret (or the live code) goes to the clipboard.
#[derive(Component)]
struct CopyRow(usize);

/// Tap to read; tap again to hide.
#[derive(Component)]
struct RevealChip(usize);

impl Plugin for VaultWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VaultView>()
            .add_systems(OnEnter(WorldState::Vault), unseal)
            .add_systems(OnExit(WorldState::Vault), seal_page)
            .add_systems(Update, forget_clipboard)
            .add_systems(
                Update,
                (tick_page, handle_copy, handle_reveal).run_if(in_state(WorldState::Vault)),
            );
    }
}

/// The selected native attachment is the vault owner. No ambient robot key.
fn unseal(mut commands: Commands, mut view: ResMut<VaultView>, who: Option<Res<Identity>>) {
    load_view(&mut view,who.as_deref());
    build_page(&mut commands,&view);
}
fn load_view(view:&mut VaultView, who:Option<&Identity>) {
    view.entries.clear();view.revealed=None;view.identity=who.cloned();
    match who.ok_or_else(||"select a controlled neuron to open its vault".to_owned()).and_then(|who|who.private_entries("view")) {
        Ok(entries)=>{view.entries=entries;view.error=None;},
        Err(error)=>view.error=Some(error),
    }
}
fn same_capture(a:Option<&Identity>,b:Option<&Identity>)->bool {
    match (a,b){(None,None)=>true,(Some(a),Some(b))=>a.attachment==b.attachment&&a.revision==b.revision&&a.network==b.network,_=>false}
}

/// Leaving drops the plaintext with the page. The copied-string tail stays
/// so the 30-second clipboard clear still happens from other worlds.
fn seal_page(
    mut commands: Commands,
    mut view: ResMut<VaultView>,
    roots: Query<Entity, With<VaultRoot>>,
    mut texts: Query<&mut Text,With<VaultText>>,
) {
    for mut text in &mut texts { text.0.zeroize(); }
    view.entries.clear();
    view.identity = None;
    view.revealed = None;
    for e in &roots {
        commands.entity(e).despawn();
    }
}

/// Repaint once a second — the otp codes and their countdowns are live.
fn tick_page(
    time: Res<Time>, mut timer: Local<f32>, mut reload: Local<f32>,
    mut commands: Commands, mut view: ResMut<VaultView>,
    roots: Query<Entity,With<VaultRoot>>, who: Option<Res<Identity>>,
    mut texts: Query<&mut Text,With<VaultText>>,
) {
    *reload += time.delta_secs();
    let changed=!same_capture(view.identity.as_ref(),who.as_deref());
    if changed || *reload>=2.0 {
        *reload=0.0;
        let revealed=if changed{None}else{view.revealed.and_then(|i|view.entries.get(i).map(|e|e.name.clone()))};
        load_view(&mut view,who.as_deref());
        view.revealed=revealed.and_then(|name|view.entries.iter().position(|e|e.name==name));
        for mut text in &mut texts {text.0.zeroize();}
        for e in &roots {commands.entity(e).despawn();}
        build_page(&mut commands,&view);*timer=0.0;return;
    }
    *timer += time.delta_secs();
    let has_otp = view.entries.iter().any(|e| e.kind == "otp");
    if *timer < 1.0 || (!has_otp && !view.is_changed()) {
        if view.is_changed() && !view.is_added() {
            // A reveal or copy changed the view mid-second: repaint now.
        } else {
            return;
        }
    }
    *timer = 0.0;
    for mut text in &mut texts {text.0.zeroize();}
    for e in &roots {
        commands.entity(e).despawn();
    }
    build_page(&mut commands, &view);
}

fn build_page(commands: &mut Commands, view: &VaultView) {
    let root = commands
        .spawn((
            VaultRoot,
            ContentRoot,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(CHROME_TOP_H),
                bottom: Val::Px(CHROME_BOTTOM_H),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::DARK_BASE),
        ))
        .id();

    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                max_width: Val::Px(theme::MEASURE),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(theme::G * 3.0)),
                row_gap: Val::Px(theme::G),
                ..default()
            },
            ChildOf(root),
        ))
        .id();

    let text = |commands: &mut Commands, parent: Entity, s: String, size: f32, color: Color| {
        commands.spawn((
            Text::new(s),
            VaultText,
            TextFont {
                font_size: size,
                ..default()
            },
            TextColor(color),
            ChildOf(parent),
        ));
    };

    text(
        commands,
        page,
        "vault".into(),
        theme::H2,
        theme::TEXT_PRIMARY,
    );

    if let Some(err) = &view.error {
        text(commands, page, err.clone(), theme::BODY, theme::ACID_RED);
        return;
    }

    text(
        commands,
        page,
        "tap a name to copy (clears in 30s). tap show to read, tap again to hide".into(),
        theme::CAPTION,
        theme::TEXT_DIM,
    );

    if view.entries.is_empty() {
        text(
            commands,
            page,
            "empty - seal something:  vault add <name> <kind> <secret>   \
             kinds: password key seed otp custom"
                .into(),
            theme::BODY,
            theme::TEXT_DIM,
        );
        return;
    }

    let unix = store::now();
    for (i, entry) in view.entries.iter().enumerate() {
        let row = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(Val::Px(theme::G * 1.5), Val::Px(theme::G)),
                    border: UiRect::all(Val::Px(1.0)),
                    column_gap: Val::Px(theme::G),
                    ..default()
                },
                BackgroundColor(theme::DARK_BASE),
                BorderColor::all(theme::BORDER),
                ChildOf(page),
            ))
            .id();

        let left = commands
            .spawn((
                CopyRow(i),
                Button,
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(theme::G * 1.5),
                    flex_grow: 1.0,
                    ..default()
                },
                ChildOf(row),
            ))
            .id();
        let is_identity = i == 0 && entry.name == "identity" && entry.created == 0;
        text(
            commands,
            left,
            entry.name.clone(),
            theme::BODY,
            if is_identity {
                theme::ACID_GREEN
            } else {
                theme::TEXT_PRIMARY
            },
        );
        text(
            commands,
            left,
            if is_identity {
                "seed - the key behind your address and every PUSSY it earned".into()
            } else {
                entry.kind.clone()
            },
            theme::CAPTION,
            theme::TEXT_DIM,
        );

        let right = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(theme::G * 1.5),
                    ..default()
                },
                ChildOf(row),
            ))
            .id();

        if entry.kind == "otp" {
            match store::totp(&entry.value, unix) {
                Some((code, left_s)) => {
                    text(commands, right, code, theme::H3, theme::ACID_GREEN);
                    text(
                        commands,
                        right,
                        format!("{left_s}s"),
                        theme::CAPTION,
                        theme::TEXT_DIM,
                    );
                }
                None => text(
                    commands,
                    right,
                    "bad otp secret".into(),
                    theme::CAPTION,
                    theme::ACID_RED,
                ),
            }
        } else if view.revealed == Some(i) {
            text(
                commands,
                right,
                entry.value.clone(),
                theme::BODY,
                theme::ACID_YELLOW,
            );
        } else {
            text(
                commands,
                right,
                mask(&entry.value),
                theme::BODY,
                theme::TEXT_DIM,
            );
        }

        let chip = commands
            .spawn((
                RevealChip(i),
                Button,
                Node {
                    padding: UiRect::axes(Val::Px(theme::G), Val::Px(theme::G * 0.5)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(theme::DARK_BASE),
                BorderColor::all(theme::BORDER),
                ChildOf(right),
            ))
            .id();
        text(
            commands,
            chip,
            "show".into(),
            theme::CAPTION,
            theme::TEXT_DIM,
        );
    }
}

fn mask(value: &str) -> String {
    "*".repeat(value.chars().count().min(12))
}

/// Tap a row: its secret (or the code of the moment) goes to the clipboard
/// with a 30-second fuse.
fn handle_copy(
    interactions:Query<(&Interaction,&CopyRow),Changed<Interaction>>,
    mut view:ResMut<VaultView>,mut notice:ResMut<super::Notice>,who:Option<Res<Identity>>,
) {
    for (i,row) in &interactions {
        if *i!=Interaction::Pressed {continue;}
        if !same_capture(view.identity.as_ref(),who.as_deref()) {view.entries.clear();view.revealed=None;continue;}
        let Some(name)=view.entries.get(row.0).map(|e|e.name.clone()) else {continue};
        let result=who.as_deref().ok_or("no selected vault owner".into()).and_then(|who|who.with_private_entries("copy",|entries| {
            let entry=entries.iter().find(|e|e.name==name).ok_or("entry changed before copy")?;
            let payload=if entry.kind=="otp" {store::totp(&entry.value,store::now()).ok_or("invalid OTP entry")?.0}else{entry.value.clone()};
            let payload=Zeroizing::new(payload);
            crate::shell::clipboard::write_clipboard(&payload).map_err(|e|format!("clipboard: {e}"))?;
            // The timeout survives a later failure to persist the action receipt.
            view.copied=Some((payload,Instant::now()));
            Ok(())
        }));
        match result {Ok(())=>notice.show("copied - clears in 30s"),Err(e)=>{view.entries.clear();view.revealed=None;notice.show(e);}}
    }
}

/// The fuse: 30 seconds after a copy, if the clipboard still holds our
/// secret, blank it. If the owner copied something else since, leave it.
fn forget_clipboard(mut view: ResMut<VaultView>) {
    let due = matches!(&view.copied, Some((_, at)) if at.elapsed().as_secs() >= 30);
    if !due {
        return;
    }
    let (secret, _) = view.copied.take().expect("checked above");
    if let Ok(current) = crate::shell::clipboard::read_clipboard() {
        let current=Zeroizing::new(current);
        if *current == *secret {
            let _ = crate::shell::clipboard::write_clipboard("");
        }
    }
}

/// Tap show to read; tap again to hide. Hold-to-reveal dies on a tap:
/// Pressed and Released fire in the same gesture, so the words vanished
/// before anyone could read them.
fn handle_reveal(
    interactions: Query<(&Interaction,&RevealChip),Changed<Interaction>>,
    mut view:ResMut<VaultView>,who:Option<Res<Identity>>,mut notice:ResMut<super::Notice>,
) {
    for (i,chip) in &interactions {
        if *i!=Interaction::Pressed {continue;}
        if view.revealed==Some(chip.0) {view.revealed=None;continue;}
        if !same_capture(view.identity.as_ref(),who.as_deref()) {view.entries.clear();view.revealed=None;continue;}
        let Some(name)=view.entries.get(chip.0).map(|e|e.name.clone()) else {continue};
        match who.as_deref().ok_or("no selected vault owner".into()).and_then(|who|who.private_entries("reveal")) {
            Ok(entries)=>{view.revealed=entries.iter().position(|e|e.name==name);view.entries=entries;},
            Err(e)=>{view.entries.clear();view.revealed=None;notice.show(e);}
        }
    }
}
/// Selection/revocation clears both owned entries and rendered text immediately.
/// Clipboard expiry remains active independently of the view.
pub(crate) fn invalidate(world:&mut World) {
    if let Some(mut view)=world.get_resource_mut::<VaultView>() {view.entries.clear();view.revealed=None;view.identity=None;}
    let mut texts=world.query_filtered::<&mut Text,With<VaultText>>();
    for mut text in texts.iter_mut(world) {text.0.zeroize();}
    let mut roots=world.query_filtered::<Entity,With<VaultRoot>>();
    let entities:Vec<_>=roots.iter(world).collect();
    for entity in entities {world.entity_mut(entity).despawn();}
}

// ── the commander verbs ─────────────────────────────────────────────────
//
// Called from com BEFORE anything is echoed, remembered or cast. The
// return value is what com may say out loud — never the secret.

pub fn handle_command(rest: &str, who: Option<&Identity>) -> String {
    let rest = rest.trim();
    if let Some(spec) = rest.strip_prefix("add ") {
        let mut it = spec.splitn(3, char::is_whitespace);
        let (Some(name), Some(kind), Some(value)) = (it.next(), it.next(), it.next()) else {
            return "vault add <name> <kind> <secret>   kinds: password key seed otp custom".into();
        };
        if !store::KINDS.contains(&kind) {
            return "vault: unknown kind - use password key seed otp custom".into();
        }
        if name == "identity" {return "vault: identity belongs to selected custody; choose another name".into();}
        let Some(who)=who else {return "vault: select a controlled neuron".into()};
        let result=who.with_private("add",|vault| {
            let mut snapshot=vault.load()?;
            if entry_pos(&snapshot.entries,name).is_some(){return Err("entry already exists".into());}
            snapshot.entries.push(store::Entry{name:name.into(),kind:kind.into(),value:value.trim().into(),created:store::now()});
            vault.save(cyb_core::robot::host::nonce()?,&snapshot)?;Ok(())
        });
        match result {Ok(())=>"vault: entry sealed".into(),Err(e)=>format!("vault: {e}")}
    } else if let Some(name)=rest.strip_prefix("rm ") {
        let name=name.trim();let Some(who)=who else {return "vault: select a controlled neuron".into()};
        if name=="identity" {return "vault: selected custody is managed by neuron commands".into();}
        let result=who.with_private("remove",|vault| {
            let mut snapshot=vault.load()?;
            let i=entry_pos(&snapshot.entries,name).ok_or("entry does not exist")?;
            snapshot.entries.remove(i);
            vault.save(cyb_core::robot::host::nonce()?,&snapshot)?;Ok(())
        });
        match result{Ok(())=>"vault: entry removed".into(),Err(e)=>format!("vault: {e}")}
    } else {
        "vault add <name> <kind> <secret>  |  vault rm <name>  |  vault".into()
    }
}

fn entry_pos(entries: &[store::Entry], name: &str) -> Option<usize> {
    entries.iter().position(|e| e.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_never_contains_a_secret() {
        let said = handle_command("add onlynamekind",None);
        assert!(said.contains("vault add"));
        let said = handle_command("",None);
        assert!(said.contains("vault add"));
    }

    #[test]
    fn unknown_kind_is_refused() {
        let said = handle_command("add x pin 1234",None);
        assert!(said.contains("unknown kind"), "{said}");
        assert!(
            !said.contains("1234"),
            "secret leaked into the reply: {said}"
        );
    }

    #[test]
    fn masks_are_bounded() {
        assert_eq!(mask("ab"), "**");
        assert_eq!(mask(&"x".repeat(100)).len(), 12);
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    use crate::worlds::{SharedGraphSession,identity::{self,RobotRegistry,RobotHost}};
    use cyb_core::{GraphSession,robot::{Registry,host::Host,remote}};
    #[test]
    fn private_vault_uses_selected_custody_rejects_revocation_and_keeps_secrets_out_of_history() {
        let dir=tempfile::tempdir().unwrap();let directory=dir.path().join("robot");
        let session=GraphSession::ephemeral();let registry=Registry::from_database(session.database()).unwrap();
        let host=Host::new(dir.path().into(),directory.clone(),"test-device".into()).unwrap();
        let mut world=World::new();world.insert_resource(super::super::Notice::default());world.insert_resource(VaultView::default());
        world.insert_resource(RobotRegistry(registry.clone()));world.insert_resource(RobotHost(host.clone()));
        world.insert_resource(SharedGraphSession{session:std::sync::Arc::new(std::sync::Mutex::new(session)),version:std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))});
        host.execute(&registry,&["create","a",&remote::hex(&[1;32])]).unwrap();identity::refresh(&mut world).unwrap();
        let first=world.resource::<Identity>().clone();
        assert_eq!(handle_command("add canary password private-canary",Some(&first)),"vault: entry sealed");
        let entries=first.private_entries("view").unwrap();assert_eq!(entries.len(),2);assert_eq!(entries[1].value,"private-canary");
        assert!(!directory.join("mnemonic").exists());assert!(!directory.join("vault.enc").exists());
        host.execute(&registry,&["create","b",&remote::hex(&[2;32])]).unwrap();identity::refresh(&mut world).unwrap();
        let second=world.resource::<Identity>().clone();assert_eq!(second.private_entries("view").unwrap().len(),1);
        assert_ne!(entries[0].value,second.private_entries("view").unwrap()[0].value);
        // Work captured under the first key stays first even after the UI switch.
        assert_eq!(first.private_entries("view").unwrap()[1].value,"private-canary");
        host.execute(&registry,&["revoke",&remote::hex(&first.attachment)]).unwrap();
        assert!(first.private_entries("copy").is_err());
        assert!(!handle_command("rm canary",Some(&first)).contains("removed"));
        host.execute(&registry,&["watch-foreign","cosmos","address","network"]).unwrap();identity::refresh(&mut world).unwrap();
        assert!(!world.contains_resource::<Identity>());assert!(world.resource::<VaultView>().entries.is_empty());
        let mut after=None;
        loop {let (next,actions)=registry.actions(after).unwrap();for action in actions {assert_eq!(action.kind,"vault/access");assert!(!action.payload.windows(6).any(|b|b==b"canary"));}if next==after{break}after=next;}
        assert!(world.resource::<SharedGraphSession>().session.lock().unwrap().is_empty());
    }
}
