use super::super::{ComInbox, Notice, Speaker};
use super::*;

pub fn command(world: &mut World, line: &str) -> bool {
    let words: Vec<_> = line.split_whitespace().collect();
    if words.first() != Some(&"neuron") {
        return false;
    }
    let registry = world.resource::<RobotRegistry>().0.clone();
    let changed = !matches!(&words[1..], [] | ["list"]);
    let result = home()
        .and_then(|home| robot::host::Host::new(home.clone(), home.join("cyb"), device()))
        .and_then(|host| host.execute(&registry, &words[1..]))
        .and_then(|said| {
            if changed {
                refresh(world)?;
                world.resource_mut::<RobotRegistry>().set_changed();
            }
            Ok(said)
        });
    let said = result.unwrap_or_else(|e| format!("neuron: {e}"));
    world.resource_mut::<Notice>().show(said.clone());
    world.resource_mut::<ComInbox>().say(Speaker::System, said);
    true
}
