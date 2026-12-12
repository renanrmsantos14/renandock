//! Avisos do Sistema Betinhos no dock (feature `docs/features/categoria-betinhos`). `regra` is the pure decision of what becomes a
//! notice (a port of the Sistema's `notificacoesDesktop/dominio.ts` + `executarCiclo`, so the dock warns exactly as the Sistema
//! does); `auth` is the Microsoft sign-in (PKCE, refresh token under DPAPI); `dataverse` is the read-only (GET) Web API client.

// The settings page (next task) is the last piece; until then part of the API is called only by the tests.
#![allow(dead_code)]

pub mod auth;
pub mod ciclo;
pub mod dataverse;
pub mod regra;
