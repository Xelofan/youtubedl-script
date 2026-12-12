use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use std::sync::Once;

use ureq::Agent;

use crate::error::{Error, Result};

static PROVIDER: Once = Once::new();

#[allow(deprecated)]
fn install_crypto_provider() {
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

pub fn agent() -> Agent {
    install_crypto_provider();
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .max_redirects(10)
        .user_agent(concat!("ytdlp-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn agent_any_status() -> Agent {
    install_crypto_provider();
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .max_redirects(10)
        .http_status_as_error(false)
        .user_agent(concat!("ytdlp-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn get_string(agent: &Agent, url: &str, accept: &str) -> Result<String> {
    let mut response = agent.get(url).header("Accept", accept).call()?;
    Ok(response.body_mut().read_to_string()?)
}

pub fn download<F>(agent: &Agent, url: &str, dest: &Path, mut progress: F) -> Result<u64>
where
    F: FnMut(u64, Option<u64>),
{
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut response = agent.get(url).call()?;
    let total = response.body().content_length();
    let mut reader = response.body_mut().as_reader();
    let mut file = std::fs::File::create(dest)?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut written = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| Error::Net(e.to_string()))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
        written += read as u64;
        progress(written, total);
    }
    file.flush()?;
    Ok(written)
}
