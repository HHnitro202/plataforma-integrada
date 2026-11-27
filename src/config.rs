use anyhow::{Context, Result};

pub(crate) fn setting(name: &'static str) -> Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) => return Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => {}
        Err(_) => anyhow::bail!("Could not read {name}"),
    }
    match dotenvy::dotenv_iter() {
        Ok(entries) => {
            for entry in entries {
                let (key, value) = entry.map_err(|_| anyhow::anyhow!("Could not parse .env"))?;
                if key == name {
                    return Ok(Some(value));
                }
            }
        }
        Err(error) if error.not_found() => {}
        Err(error) => return Err(error).context("Could not open .env"),
    }
    Ok(None)
}
