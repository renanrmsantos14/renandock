//! Avisos do Sistema Betinhos no dock (feature `docs/features/categoria-betinhos`). `regra` is the pure decision of what becomes a
//! notice (a port of the Sistema's `notificacoesDesktop/dominio.ts` + `executarCiclo`, so the dock warns exactly as the Sistema
//! does); `auth` is the Microsoft sign-in (PKCE, refresh token under DPAPI); `dataverse` is the read-only (GET) Web API client;
//! `ciclo` runs it all in exactly one process (the main one or the dock's) and is what the settings page talks to.
//!
//! The files live in `%APPDATA%\RenanDock\betinhos\`, outside `%LOCALAPPDATA%\renandock`, which Velopack's setup wipes.

use std::path::{Path, PathBuf};

use auth::Ambiente;

pub mod auth;
pub mod ciclo;
pub mod dataverse;
pub mod regra;

/// `%APPDATA%\RenanDock\betinhos\<nome>`.
fn arquivo(nome: &str) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("RenanDock").join("betinhos").join(nome))
}

/// Writes through a temporary file and a rename, so a crash leaves the old file and not half of a new one.
fn gravar(caminho: &Path, dados: &[u8]) -> std::io::Result<()> {
    if let Some(pasta) = caminho.parent() {
        std::fs::create_dir_all(pasta)?;
    }
    let mut temporario = caminho.as_os_str().to_owned();
    temporario.push(".tmp");
    std::fs::write(&temporario, dados)?;
    std::fs::rename(temporario, caminho)
}

/// The environment the setting names: "dev" is DEV, anything else (and the default) is PROD, the read-only one.
pub(crate) fn ambiente_de(s: &crate::settings::Settings) -> Ambiente {
    if s.betinhos_ambiente.eq_ignore_ascii_case(Ambiente::Dev.chave()) { Ambiente::Dev } else { Ambiente::Prod }
}
