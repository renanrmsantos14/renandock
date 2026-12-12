//! Avisos do Sistema Betinhos no dock (feature `docs/features/categoria-betinhos`). `regra` is the pure decision of what becomes a
//! notice (a port of the Sistema's `notificacoesDesktop/dominio.ts` + `executarCiclo`, so the dock warns exactly as the Sistema
//! does); `auth` is the Microsoft sign-in (PKCE, refresh token under DPAPI); `dataverse` is the read-only (GET) Web API client.

// The parts are wired in by the next tasks of the feature; until then nothing outside the tests calls them.
#![allow(dead_code)]

pub mod auth;
pub mod dataverse;
pub mod regra;
