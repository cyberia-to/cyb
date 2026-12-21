use super::*;
use cyb_core::robot::remote::{PROFILE, hex, parse_id};
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Config {
    pub name: String,
    pub url: String,
    pub network: Option<[u8; 32]>,
    pub profile: Option<String>,
}
fn config_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("cyb/networks.toml")
}
fn validate(c: &Config) -> Result<(), String> {
    if c.name.is_empty()
        || c.name.len() > 128
        || !c
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        || c.url.len() > 2048
        || !(c.url.starts_with("https://") || c.url.starts_with("http://"))
        || c.url.contains(['?', '#'])
        || c.url.chars().any(|c| c.is_whitespace() || c.is_control())
        || c.url
            .split("://")
            .nth(1)
            .is_none_or(|v| v.is_empty() || v.starts_with('/') || v.contains('@'))
        || c.network.is_some() != c.profile.is_some()
        || c.profile.as_deref().is_some_and(|p| p != PROFILE)
    {
        return Err("invalid network name/URL or unsupported network/profile pin".into());
    }
    Ok(())
}
pub(super) fn parse_config(text: &str) -> Result<Vec<Config>, String> {
    let mut rows = Vec::new();
    let mut fields = std::collections::BTreeMap::<String, String>::new();
    let flush = |fields: &mut std::collections::BTreeMap<String, String>,
                 rows: &mut Vec<Config>|
     -> Result<(), String> {
        if fields.is_empty() {
            return Ok(());
        }
        let name = fields.remove("name").ok_or("missing network name")?;
        let url = fields
            .remove("url")
            .ok_or("missing network URL")?
            .trim_end_matches('/')
            .to_owned();
        let network = fields.remove("network").map(|s| parse_id(&s)).transpose()?;
        let profile = fields.remove("profile");
        if !fields.is_empty() {
            return Err("unknown network config field".into());
        }
        let c = Config {
            name,
            url,
            network,
            profile,
        };
        validate(&c)?;
        if rows.iter().any(|r| r.name == c.name) || rows.len() >= 64 {
            return Err("duplicate network name or more than 64 endpoints".into());
        }
        rows.push(c);
        Ok(())
    };
    let mut in_row = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[network]]" {
            flush(&mut fields, &mut rows)?;
            in_row = true;
            continue;
        }
        if !in_row {
            return Err("expected [[network]]".into());
        }
        let (key, value) = line.split_once('=').ok_or("invalid network config line")?;
        let value: String = serde_json::from_str(value.trim())
            .map_err(|_| "network values must be quoted strings")?;
        if fields.insert(key.trim().into(), value).is_some() {
            return Err("duplicate network field".into());
        }
    }
    flush(&mut fields, &mut rows)?;
    Ok(rows)
}
pub(super) fn load_config() -> Result<Vec<Config>, String> {
    match std::fs::read_to_string(config_path()) {
        Ok(s) => parse_config(&s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![Config {
            name: "pussy".into(),
            url: "https://cyb.ai/spacepussy-test".into(),
            network: None,
            profile: None,
        }]),
        Err(e) => Err(e.to_string()),
    }
}
fn encode(nets: &[Config]) -> Result<String, String> {
    let mut text = String::from(
        "# Explicit network/profile pins authorize routing. Name/URL alone is read-only.\n",
    );
    for n in nets {
        validate(n)?;
        text.push_str(&format!(
            "\n[[network]]\nname = {}\nurl = {}\n",
            serde_json::to_string(&n.name).unwrap(),
            serde_json::to_string(&n.url).unwrap()
        ));
        if let Some(network) = n.network {
            text.push_str(&format!(
                "network = \"{}\"\nprofile = \"{PROFILE}\"\n",
                hex(&network)
            ));
        }
    }
    parse_config(&text)?;
    Ok(text)
}
fn save_config(nets: &[Config]) -> Result<(), String> {
    use std::io::Write;
    let text = encode(nets)?;
    let path = config_path();
    let parent = path.parent().ok_or("invalid config parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist(&path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    std::fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn handle_command(rest: &str, hub: &NetHub) -> String {
    fn run(rest: &str, hub: &NetHub) -> Result<String, String> {
        let mut nets = load_config()?;
        let words: Vec<_> = rest.split_whitespace().collect();
        match words.as_slice(){
            []|["list"]=>return Ok(nets.iter().map(|n|format!("{} {} {}",n.name,n.url,n.network.map(|id|format!("{} {PROFILE}",hex(&id))).unwrap_or("read-only; net pin NAME NETWORK_HEX".into()))).collect::<Vec<_>>().join(" | ")),
            ["add",name,url]=>{
                if nets.iter().any(|n|n.name==*name){return Err("name already configured".into());}
                nets.push(Config{name:(*name).into(),url:url.trim_end_matches('/').into(),network:None,profile:None});
            }
            ["set",name,url]=>{nets.iter_mut().find(|n|n.name==*name).ok_or("unknown network name")?.url=url.trim_end_matches('/').into();}
            ["pin",name,network]=>{
                let n=nets.iter_mut().find(|n|n.name==*name).ok_or("unknown network name")?;
                n.network=Some(parse_id(network)?);n.profile=Some(PROFILE.into());
            }
            ["probe",name]=>{
                let n=nets.iter().find(|n|n.name==*name).ok_or("unknown network name")?;
                let mut r=agent().get(&format!("{}/capabilities",n.url)).call().map_err(|e|e.to_string())?;
                let v:serde_json::Value=r.body_mut().read_json().map_err(|e|e.to_string())?;
                return Ok(format!("{} network={} profile={} (pin explicitly)",n.name,v["network"],v["profile"]));
            }
            ["rm",name]=>{let before=nets.len();nets.retain(|n|n.name!=*name);if before==nets.len(){return Err("unknown network name".into());}}
            _=>return Err("net [list] | net add|set NAME URL | net probe NAME | net pin NAME NETWORK_HEX | net rm NAME".into()),
        }
        save_config(&nets)?;
        hub.reload()?;
        Ok("network configuration saved".into())
    }
    run(rest, hub).unwrap_or_else(|e| format!("net: {e}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_entries_remain_read_only_and_explicit_pins_round_trip() {
        let old = "[[network]]\nname = \"local\"\nurl = \"http://127.0.0.1:9911/\"\n";
        let mut rows = parse_config(old).unwrap();
        assert!(rows[0].network.is_none());
        rows[0].network = Some([7; 32]);
        rows[0].profile = Some(PROFILE.into());
        assert_eq!(parse_config(&encode(&rows).unwrap()).unwrap(), rows);
        for extra in [
            "name = \"duplicate\"",
            "unknown = \"ignored?\"",
            "network = \"00\"",
            "profile = \"unsigned\"",
        ] {
            assert!(parse_config(&format!("{old}{extra}\n")).is_err());
        }
    }
}
