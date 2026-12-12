//! Login Microsoft do Sistema Betinhos: OAuth 2.0 authorization code com PKCE (RFC 7636) no navegador padrão, redirect para um
//! `TcpListener` em 127.0.0.1 que aceita a volta do login e fecha.
//!
//! - Client id público da Microsoft (o mesmo dos scripts PowerShell do repositório do Sistema); não é segredo.
//! - O refresh token fica cifrado com DPAPI (usuário atual) em `%APPDATA%\RenanDock\betinhos\<ambiente>.token`, fora de
//!   `%LOCALAPPDATA%\renandock`, que o setup do Velopack apaga. O access token fica só em memória.
//! - Nada aqui grava log com token, código, refresh token ou corpo de resposta; o `Debug` dos tipos com segredo imprime `***`.
//!
//! As funções puras (URL de autorização, PKCE, parse do redirect e da resposta do token, classificação de erros) têm testes; o
//! resto depende do Windows (DPAPI, BCrypt, navegador) e de login real.

use std::fmt;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

/// Client id público da Microsoft usado pelos scripts do Sistema Betinhos (aplicativo nativo, aceita `http://localhost`).
pub const CLIENT_ID: &str = "51f81489-12ee-4a9e-aaae-a2591f45987d";
const AUTORIDADE: &str = "https://login.microsoftonline.com/organizations/oauth2/v2.0";
/// Quanto o login no navegador pode demorar até desistir.
const PRAZO_LOGIN: Duration = Duration::from_secs(5 * 60);
/// Timeout das chamadas ao endpoint de token.
const PRAZO_HTTP: Duration = Duration::from_secs(15);
/// Renova o access token quando faltar menos que isto para expirar.
const FOLGA: Duration = Duration::from_secs(120);
/// Entropia extra do DPAPI: só este programa decifra o arquivo sem saber dela.
const ENTROPIA: &[u8] = b"RenanDock.Betinhos.refresh";

/// Ambiente do Dataverse. PROD é o padrão (só leitura); DEV é para teste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Ambiente {
    #[default]
    Prod,
    Dev,
}

impl Ambiente {
    /// URL da organização, sem barra no fim.
    pub fn url(self) -> &'static str {
        match self {
            Ambiente::Prod => "https://orgf261ae8e.crm2.dynamics.com",
            Ambiente::Dev => "https://org23b93544.crm2.dynamics.com",
        }
    }

    /// Nome curto: "prod" ou "dev" (arquivo do token e configurações).
    pub fn chave(self) -> &'static str {
        match self {
            Ambiente::Prod => "prod",
            Ambiente::Dev => "dev",
        }
    }

    /// Rótulo para a tela: "PROD" ou "DEV".
    pub fn rotulo(self) -> &'static str {
        match self {
            Ambiente::Prod => "PROD",
            Ambiente::Dev => "DEV",
        }
    }

    fn escopo(self) -> String {
        format!("{}/user_impersonation offline_access openid", self.url())
    }
}

/// Erro do login ou de uma chamada ao Dataverse. As mensagens nunca trazem token, código nem corpo de resposta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Erro {
    /// Sem rede, DNS, conexão recusada ou timeout: tentar de novo no próximo ciclo.
    SemRede,
    /// O refresh token não vale mais (revogado, expirado, senha trocada): só um novo login resolve.
    LoginExpirado,
    /// Resposta HTTP fora de 2xx (5xx: tentar de novo; 4xx: problema da consulta ou de permissão).
    Http(u16),
    /// Resposta que não deu para ler (JSON inválido, campo faltando). O texto é nosso, não o corpo recebido.
    Resposta(String),
    /// O login no navegador não terminou: cancelado, negado, prazo esgotado ou `state` diferente.
    Login(String),
}

impl fmt::Display for Erro {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Erro::SemRede => f.write_str("sem rede"),
            Erro::LoginExpirado => f.write_str("login expirado"),
            Erro::Http(s) => write!(f, "HTTP {s}"),
            Erro::Resposta(m) => write!(f, "resposta inesperada: {m}"),
            Erro::Login(m) => write!(f, "login não concluído: {m}"),
        }
    }
}

impl std::error::Error for Erro {}

// ---------------------------------------------------------------------------------------------------------------------------
// Funções puras
// ---------------------------------------------------------------------------------------------------------------------------

/// Base64 com alfabeto de URL e sem `=` (RFC 4648 §5), como o PKCE pede.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    const ALFABETO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for bloco in bytes.chunks(3) {
        let b = [bloco[0], *bloco.get(1).unwrap_or(&0), *bloco.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let sextetos = bloco.len() + 1;
        for i in 0..sextetos {
            s.push(char::from(ALFABETO[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    s
}

/// `code_verifier` do PKCE a partir de 32 bytes aleatórios: 43 caracteres de base64url.
pub(crate) fn pkce_verifier(aleatorio: &[u8; 32]) -> String {
    base64url(aleatorio)
}

/// `code_challenge` S256: base64url(SHA-256(verifier)).
pub(crate) fn pkce_challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// Percent-encode de um valor de query ou formulário: só os não reservados da RFC 3986 passam (`A-Z a-z 0-9 - . _ ~`).
pub(crate) fn codificar(valor: &str) -> String {
    codificar_mantendo(valor, b"")
}

/// Percent-encode que também deixa passar os bytes de `extras`.
pub(crate) fn codificar_mantendo(valor: &str, extras: &[u8]) -> String {
    let mut s = String::with_capacity(valor.len());
    for &b in valor.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') || extras.contains(&b) {
            s.push(char::from(b));
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// Desfaz o percent-encode de uma query (`+` vira espaço). Sequência `%` inválida fica como está.
pub(crate) fn decodificar(valor: &str) -> String {
    let b = valor.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// URL de autorização no navegador.
pub(crate) fn url_autorizacao(ambiente: Ambiente, redirect: &str, challenge: &str, state: &str) -> String {
    let escopo = ambiente.escopo();
    let pares: [(&str, &str); 8] = [
        ("client_id", CLIENT_ID),
        ("response_type", "code"),
        ("redirect_uri", redirect),
        ("response_mode", "query"),
        ("scope", &escopo),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ];
    let mut url = format!("{AUTORIDADE}/authorize?");
    for (i, (k, v)) in pares.iter().enumerate() {
        if i > 0 {
            url.push('&');
        }
        url.push_str(k);
        url.push('=');
        url.push_str(&codificar(v));
    }
    url.push_str("&prompt=select_account");
    url
}

/// O que voltou do navegador no redirect.
#[derive(PartialEq, Eq)]
pub(crate) enum Volta {
    /// Login aprovado: o código (segredo de uso único).
    Codigo(String),
    /// O Entra recusou ou o usuário cancelou: o `error` (`access_denied`, …) e o código `AADSTSnnnnn` da descrição, se houver. O
    /// resto da descrição fica de fora (pode trazer nome de usuário ou de tenant).
    Recusa { erro: String, aadsts: Option<String> },
    /// Outra requisição (favicon, conexão vazia, `state` ausente ou diferente): ignorar e seguir esperando.
    Outra,
}

impl fmt::Debug for Volta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Volta::Codigo(_) => f.write_str("Codigo(***)"),
            Volta::Recusa { erro, aadsts } => write!(f, "Recusa {{ erro: {erro:?}, aadsts: {aadsts:?} }}"),
            Volta::Outra => f.write_str("Outra"),
        }
    }
}

/// Lê a primeira linha da requisição HTTP (`GET /?code=…&state=… HTTP/1.1`). Só vale a volta com o `state` deste login: sem ele,
/// ou com outro, é uma requisição qualquer (outra aba, um login antigo, alguém tentando encerrar este) e o login segue esperando.
pub(crate) fn ler_volta(primeira_linha: &str, state_esperado: &str) -> Volta {
    let mut partes = primeira_linha.split_whitespace();
    let (Some("GET"), Some(alvo)) = (partes.next(), partes.next()) else {
        return Volta::Outra;
    };
    let Some((caminho, query)) = alvo.split_once('?') else {
        return Volta::Outra;
    };
    if caminho != "/" {
        return Volta::Outra;
    }
    let (mut code, mut state, mut erro, mut descricao) = (None, None, None, None);
    for par in query.split('&') {
        let (k, v) = par.split_once('=').unwrap_or((par, ""));
        let v = decodificar(v);
        match k {
            "code" => code = Some(v),
            "state" => state = Some(v),
            "error" => erro = Some(v),
            "error_description" => descricao = Some(v),
            _ => {}
        }
    }
    if !state.is_some_and(|s| mesmo_state(&s, state_esperado)) {
        return Volta::Outra;
    }
    match (code, erro) {
        (_, Some(erro)) => Volta::Recusa {
            erro: erro.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect(),
            aadsts: descricao.as_deref().and_then(codigo_aadsts),
        },
        (Some(code), None) if !code.is_empty() => Volta::Codigo(code),
        _ => Volta::Outra,
    }
}

/// O código `AADSTSnnnnn` de uma descrição de erro do Entra.
fn codigo_aadsts(descricao: &str) -> Option<String> {
    let resto = &descricao[descricao.find("AADSTS")? + 6..];
    let digitos: String = resto.chars().take_while(char::is_ascii_digit).collect();
    (!digitos.is_empty()).then(|| format!("AADSTS{digitos}"))
}

/// Compara o `state` sem atalho por byte (evita vazar por tempo quanto do valor bate).
pub(crate) fn mesmo_state(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Tokens recebidos do endpoint `/token`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Tokens {
    pub acesso: String,
    /// Vem no login e às vezes na renovação (rotação); quando vem, substitui o guardado.
    pub refresh: Option<String>,
    pub expira_em: Duration,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("acesso", &"***")
            .field("refresh", &self.refresh.as_ref().map(|_| "***"))
            .field("expira_em", &self.expira_em)
            .finish()
    }
}

/// Lê a resposta do endpoint `/token` (sucesso ou erro). `invalid_grant` e `interaction_required` viram `LoginExpirado`.
pub(crate) fn ler_resposta_token(status: u16, corpo: &str) -> Result<Tokens, Erro> {
    let json: serde_json::Value = match serde_json::from_str(corpo) {
        Ok(v) => v,
        Err(_) if (500..600).contains(&status) => return Err(Erro::Http(status)),
        Err(_) => return Err(Erro::Resposta("token: JSON inválido".into())),
    };
    if let Some(erro) = json.get("error").and_then(|e| e.as_str()) {
        return Err(match erro {
            "invalid_grant" | "interaction_required" | "consent_required" | "login_required" => Erro::LoginExpirado,
            _ if (500..600).contains(&status) || erro == "temporarily_unavailable" => Erro::Http(status),
            outro => Erro::Resposta(format!("token: {outro}")),
        });
    }
    if !(200..300).contains(&status) {
        return Err(Erro::Http(status));
    }
    let acesso = json.get("access_token").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let Some(acesso) = acesso else {
        return Err(Erro::Resposta("token: sem access_token".into()));
    };
    let expira = json.get("expires_in").and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(3600);
    Ok(Tokens {
        acesso: acesso.to_owned(),
        refresh: json.get("refresh_token").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_owned),
        expira_em: Duration::from_secs(expira),
    })
}

/// Classifica uma falha do `ureq` (o status HTTP chega como resposta, não como erro, porque o agente não o trata como erro).
pub(crate) fn classificar_ureq(e: &ureq::Error) -> Erro {
    match e {
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::BodyStalled => Erro::SemRede,
        ureq::Error::StatusCode(s) => Erro::Http(*s),
        _ => Erro::Resposta("falha HTTP".into()),
    }
}

/// Página que o navegador mostra ao voltar do login.
pub(crate) fn pagina(ok: bool) -> String {
    let texto = if ok {
        "Pronto, pode fechar esta aba e voltar ao RenanDock."
    } else {
        "O login não foi concluído. Volte ao RenanDock e tente de novo."
    };
    let corpo = format!(
        "<!doctype html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\"><title>RenanDock</title></head>\
         <body style=\"font-family:Segoe UI,sans-serif;display:grid;place-items:center;height:90vh;margin:0\"><p>{texto}</p></body></html>"
    );
    let status = if ok { "200 OK" } else { "400 Bad Request" };
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{corpo}",
        corpo.len()
    )
}

// ---------------------------------------------------------------------------------------------------------------------------
// Sessão
// ---------------------------------------------------------------------------------------------------------------------------

struct Estado {
    refresh: String,
    /// Quando foi gravado o arquivo do token que esta sessão tem (o que ela leu, ou o que ela mesma gravou ao renovar).
    marca: Option<SystemTime>,
    acesso: Option<(String, Instant)>,
    /// Depois de um `invalid_grant`, não tenta mais renovar até um novo login.
    expirada: bool,
}

/// Sessão do Dataverse de um ambiente: o refresh token (cifrado em disco) e o access token em memória.
/// Pode ser compartilhada entre threads (`Arc<Sessao>`); a renovação acontece sob a trava.
pub struct Sessao {
    ambiente: Ambiente,
    estado: Mutex<Estado>,
}

impl fmt::Debug for Sessao {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessao").field("ambiente", &self.ambiente).field("tokens", &"***").finish()
    }
}

/// Login interativo no navegador padrão: devolve o refresh token, que o chamador grava com [`guardar`] se o login ainda valer.
/// Bloqueia até o login voltar (no máximo 5 min, ou até `cancelado()`): chame numa thread própria.
pub fn entrar(ambiente: Ambiente, cancelado: &dyn Fn() -> bool) -> Result<String, Erro> {
    let verifier = pkce_verifier(&aleatorio::<32>()?);
    let challenge = pkce_challenge(&verifier);
    let state = base64url(&aleatorio::<16>()?);

    let ouvinte = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Erro::Login("porta local indisponível".into()))?;
    let porta = ouvinte.local_addr().map_err(|_| Erro::Login("porta local indisponível".into()))?.port();
    let redirect = format!("http://localhost:{porta}");

    abrir_navegador(&url_autorizacao(ambiente, &redirect, &challenge, &state))?;
    log::info!("betinhos: login aberto no navegador ({})", ambiente.rotulo());

    let code = esperar_volta(&ouvinte, &state, cancelado)?;
    drop(ouvinte);

    let tokens = trocar(&[
        ("client_id", CLIENT_ID),
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("code_verifier", verifier.as_str()),
        ("scope", ambiente.escopo().as_str()),
    ])?;
    log::info!("betinhos: login concluído ({})", ambiente.rotulo());
    tokens.refresh.ok_or_else(|| Erro::Resposta("token: sem refresh_token".into()))
}

impl Sessao {
    /// Sessão guardada de um login anterior (sem rede: o access token vem na primeira chamada). `None` sem arquivo ou se o
    /// arquivo não decifra (outro usuário do Windows, arquivo corrompido).
    pub fn carregar(ambiente: Ambiente) -> Option<Sessao> {
        let caminho = arquivo(ambiente)?;
        let marca = marca(ambiente);
        let cifrado = std::fs::read(&caminho).ok()?;
        let claro = match desproteger(&cifrado) {
            Ok(c) => c,
            Err(_) => {
                log::warn!("betinhos: token guardado ({}) não decifra; é preciso entrar de novo", ambiente.rotulo());
                return None;
            }
        };
        let refresh = String::from_utf8(claro).ok().filter(|s| !s.is_empty())?;
        Some(Sessao { ambiente, estado: Mutex::new(Estado { refresh, marca, acesso: None, expirada: false }) })
    }

    /// Esquece o login do ambiente: apaga o arquivo do token. Sessões já abertas continuam até o access token expirar.
    pub fn sair(ambiente: Ambiente) {
        if let Some(caminho) = arquivo(ambiente) {
            match std::fs::remove_file(&caminho) {
                Ok(()) => log::info!("betinhos: login esquecido ({})", ambiente.rotulo()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => log::warn!("betinhos: não apagou o token ({}): {}", ambiente.rotulo(), e.kind()),
            }
        }
    }

    pub fn ambiente(&self) -> Ambiente {
        self.ambiente
    }

    /// Quando foi gravado o token que esta sessão tem.
    pub fn marca(&self) -> Option<SystemTime> {
        self.estado.lock().marca
    }

    /// O arquivo do token ainda é o desta sessão: ninguém saiu nem entrou de novo (em qualquer processo) desde que ela o leu.
    pub fn vigente(&self) -> bool {
        marca(self.ambiente) == self.marca()
    }

    /// Access token válido, renovando pelo refresh token quando falta pouco para expirar.
    pub fn token(&self) -> Result<String, Erro> {
        let mut estado = self.estado.lock();
        if let Some((acesso, ate)) = &estado.acesso
            && Instant::now() + FOLGA < *ate
        {
            return Ok(acesso.clone());
        }
        self.renovar_com(&mut estado)
    }

    /// Força a renovação (o Dataverse respondeu 401 a um token que parecia válido).
    pub fn renovar(&self) -> Result<String, Erro> {
        let mut estado = self.estado.lock();
        self.renovar_com(&mut estado)
    }

    fn renovar_com(&self, estado: &mut Estado) -> Result<String, Erro> {
        if estado.expirada {
            return Err(Erro::LoginExpirado);
        }
        let resultado = trocar(&[
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", estado.refresh.as_str()),
            ("scope", self.ambiente.escopo().as_str()),
        ]);
        let tokens = match resultado {
            Ok(t) => t,
            Err(e) => {
                if e == Erro::LoginExpirado {
                    estado.expirada = true;
                    estado.acesso = None;
                }
                log::warn!("betinhos: renovação do token falhou ({}): {e}", self.ambiente.rotulo());
                return Err(e);
            }
        };
        if let Some(novo) = tokens.refresh
            && novo != estado.refresh
        {
            // rotação: o novo substitui o antigo no disco, mas só se o arquivo ainda for o que esta sessão tem; um Sair (arquivo
            // apagado) ou um login novo (outro arquivo) depois dela ganha. Se não gravar, o antigo ainda vale por um tempo.
            if marca(self.ambiente) == estado.marca {
                match guardar(self.ambiente, &novo) {
                    Ok(()) => estado.marca = marca(self.ambiente),
                    Err(e) => log::warn!("betinhos: não gravou o refresh token renovado: {e}"),
                }
            }
            estado.refresh = novo;
        }
        estado.acesso = Some((tokens.acesso.clone(), Instant::now() + tokens.expira_em));
        Ok(tokens.acesso)
    }
}

/// Agente HTTP com os certificados do Windows (mesma escolha do instalador) e o status HTTP como resposta, não como erro.
pub(crate) fn agente() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .timeout_global(Some(PRAZO_HTTP))
        .http_status_as_error(false)
        .build()
        .into()
}

/// POST no endpoint `/token` (troca do código ou renovação).
fn trocar(form: &[(&str, &str)]) -> Result<Tokens, Erro> {
    let mut resposta = agente()
        .post(format!("{AUTORIDADE}/token"))
        .header("Accept", "application/json")
        .send_form(form.iter().copied())
        .map_err(|e| classificar_ureq(&e))?;
    let status = resposta.status().as_u16();
    let corpo = resposta.body_mut().read_to_string().map_err(|e| classificar_ureq(&e))?;
    ler_resposta_token(status, &corpo)
}

/// Espera a volta do navegador deste login (ver [`ler_volta`]), responde a página e devolve o código.
fn esperar_volta(ouvinte: &TcpListener, state: &str, cancelado: &dyn Fn() -> bool) -> Result<String, Erro> {
    ouvinte.set_nonblocking(true).map_err(|_| Erro::Login("porta local indisponível".into()))?;
    let fim = Instant::now() + PRAZO_LOGIN;
    loop {
        if cancelado() {
            return Err(Erro::Login("cancelado".into()));
        }
        if Instant::now() >= fim {
            return Err(Erro::Login("prazo de 5 minutos esgotado".into()));
        }
        let mut conexao = match ouvinte.accept() {
            Ok((c, _)) => c,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(_) => return Err(Erro::Login("porta local fechou".into())),
        };
        let Some(linha) = primeira_linha(&mut conexao) else {
            continue;
        };
        match ler_volta(&linha, state) {
            Volta::Outra => {
                let _ = conexao.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
            Volta::Recusa { erro, aadsts } => {
                let _ = conexao.write_all(pagina(false).as_bytes());
                log::warn!("betinhos: login recusado: {erro} {}", aadsts.as_deref().unwrap_or(""));
                return Err(Erro::Login(if erro == "access_denied" { "cancelado".to_owned() } else { erro }));
            }
            Volta::Codigo(code) => {
                let _ = conexao.write_all(pagina(true).as_bytes());
                let _ = conexao.flush();
                return Ok(code);
            }
        }
    }
}

/// Primeira linha da requisição, lida até `\r\n` (no máximo 16 KB, 5 s).
fn primeira_linha(conexao: &mut TcpStream) -> Option<String> {
    conexao.set_nonblocking(false).ok()?;
    conexao.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut lido = Vec::with_capacity(2048);
    let mut buf = [0u8; 2048];
    while lido.len() < 16 * 1024 {
        let n = conexao.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        lido.extend_from_slice(&buf[..n]);
        if let Some(p) = lido.windows(2).position(|w| w == b"\r\n") {
            lido.truncate(p);
            return String::from_utf8(lido).ok();
        }
    }
    None
}

/// `%APPDATA%\RenanDock\betinhos\<ambiente>.token`.
fn arquivo(ambiente: Ambiente) -> Option<PathBuf> {
    super::arquivo(&format!("{}.token", ambiente.chave()))
}

/// Quando foi gravado o token do ambiente; `None` sem login. É por ela que o processo do ciclo percebe um login novo ou um Sair
/// feito em outro processo.
pub fn marca(ambiente: Ambiente) -> Option<SystemTime> {
    std::fs::metadata(arquivo(ambiente)?).and_then(|m| m.modified()).ok()
}

/// Cifra e grava o refresh token.
pub fn guardar(ambiente: Ambiente, refresh: &str) -> Result<(), Erro> {
    let caminho = arquivo(ambiente).ok_or_else(|| Erro::Resposta("sem pasta %APPDATA%".into()))?;
    super::gravar(&caminho, &proteger(refresh.as_bytes())?).map_err(|e| Erro::Resposta(format!("gravar token: {}", e.kind())))
}

// ---------------------------------------------------------------------------------------------------------------------------
// Windows: aleatoriedade, DPAPI, navegador
// ---------------------------------------------------------------------------------------------------------------------------

#[cfg(windows)]
fn aleatorio<const N: usize>() -> Result<[u8; N], Erro> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut b = [0u8; N];
    let st = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if st.is_ok() { Ok(b) } else { Err(Erro::Login("gerador aleatório do Windows falhou".into())) }
}

#[cfg(windows)]
fn dpapi(entrada: &[u8], cifrar: bool) -> Result<Vec<u8>, Erro> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let dados = CRYPT_INTEGER_BLOB { cbData: entrada.len() as u32, pbData: entrada.as_ptr().cast_mut() };
    let entropia = CRYPT_INTEGER_BLOB { cbData: ENTROPIA.len() as u32, pbData: ENTROPIA.as_ptr().cast_mut() };
    let mut saida = CRYPT_INTEGER_BLOB::default();
    // SAFETY: os blobs de entrada apontam para fatias vivas durante a chamada (a API só lê); a saída é alocada pelo sistema com
    // LocalAlloc, copiada e liberada com LocalFree.
    unsafe {
        let r = if cifrar {
            CryptProtectData(&dados, windows::core::w!("RenanDock Betinhos"), Some(&raw const entropia), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida)
        } else {
            CryptUnprotectData(&dados, None, Some(&raw const entropia), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida)
        };
        if r.is_err() || saida.pbData.is_null() {
            return Err(Erro::Resposta("DPAPI falhou".into()));
        }
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        if !cifrar {
            std::ptr::write_bytes(saida.pbData, 0, saida.cbData as usize);
        }
        let _ = LocalFree(Some(HLOCAL(saida.pbData.cast())));
        Ok(v)
    }
}

#[cfg(windows)]
fn proteger(claro: &[u8]) -> Result<Vec<u8>, Erro> {
    dpapi(claro, true)
}

#[cfg(windows)]
fn desproteger(cifrado: &[u8]) -> Result<Vec<u8>, Erro> {
    dpapi(cifrado, false)
}

/// Abre a URL no navegador padrão pelo shell (sem janela de terminal).
#[cfg(windows)]
fn abrir_navegador(url: &str) -> Result<(), Erro> {
    rf_win::shell::open(std::path::Path::new(url)).map_err(|_| Erro::Login("não abriu o navegador".into()))
}

// Fora do Windows (só para os testes das funções puras numa máquina Linux): sem DPAPI, sem login.
#[cfg(not(windows))]
fn aleatorio<const N: usize>() -> Result<[u8; N], Erro> {
    Err(Erro::Login("só no Windows".into()))
}
#[cfg(not(windows))]
fn proteger(_: &[u8]) -> Result<Vec<u8>, Erro> {
    Err(Erro::Resposta("DPAPI só no Windows".into()))
}
#[cfg(not(windows))]
fn desproteger(_: &[u8]) -> Result<Vec<u8>, Erro> {
    Err(Erro::Resposta("DPAPI só no Windows".into()))
}
#[cfg(not(windows))]
fn abrir_navegador(_: &str) -> Result<(), Erro> {
    Err(Erro::Login("só no Windows".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 7636, apêndice B
    const RFC_BYTES: [u8; 32] = [
        116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212, 37, 77, 105, 214, 191, 240, 91, 88, 5, 88, 83,
        132, 141, 121,
    ];
    const RFC_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const RFC_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[test]
    fn pkce_bate_com_o_vetor_da_rfc_7636() {
        assert_eq!(pkce_verifier(&RFC_BYTES), RFC_VERIFIER);
        assert_eq!(pkce_challenge(RFC_VERIFIER), RFC_CHALLENGE);
    }

    #[test]
    fn base64url_sem_preenchimento() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(base64url(&[0u8; 32]).len(), 43);
    }

    #[test]
    fn percent_encode_so_deixa_os_nao_reservados() {
        assert_eq!(codificar("aZ09-._~"), "aZ09-._~");
        assert_eq!(codificar("a b/c:d?e&f=g"), "a%20b%2Fc%3Ad%3Fe%26f%3Dg");
        assert_eq!(codificar("ç"), "%C3%A7");
        assert_eq!(codificar_mantendo("$filter", b"$"), "$filter");
    }

    #[test]
    fn decodificar_desfaz_o_encode() {
        assert_eq!(decodificar("a%20b+c%2Fd"), "a b c/d");
        assert_eq!(decodificar("%C3%A7"), "ç");
        assert_eq!(decodificar("100%"), "100%");
        assert_eq!(decodificar("%zz"), "%zz");
        assert_eq!(decodificar("a%2"), "a%2");
        for s in ["https://org.crm2.dynamics.com/user_impersonation offline_access", "ação & reação = 100%"] {
            assert_eq!(decodificar(&codificar(s)), s);
        }
    }

    #[test]
    fn url_de_autorizacao_tem_os_parametros() {
        let url = url_autorizacao(Ambiente::Dev, "http://localhost:51234", RFC_CHALLENGE, "st4te");
        assert!(url.starts_with("https://login.microsoftonline.com/organizations/oauth2/v2.0/authorize?client_id=51f81489-12ee-4a9e-aaae-a2591f45987d&"));
        assert!(url.contains("&response_type=code&"));
        assert!(url.contains("&redirect_uri=http%3A%2F%2Flocalhost%3A51234&"));
        assert!(url.contains("&response_mode=query&"));
        assert!(url.contains(
            "&scope=https%3A%2F%2Forg23b93544.crm2.dynamics.com%2Fuser_impersonation%20offline_access%20openid&"
        ));
        assert!(url.contains("&state=st4te&"));
        assert!(url.contains(&format!("&code_challenge={RFC_CHALLENGE}&code_challenge_method=S256")));
        assert!(url.ends_with("&prompt=select_account"));
        assert!(!url.contains(' '));
    }

    #[test]
    fn ambientes() {
        assert_eq!(Ambiente::default(), Ambiente::Prod);
        assert_eq!(Ambiente::Prod.url(), "https://orgf261ae8e.crm2.dynamics.com");
        assert_eq!(Ambiente::Dev.url(), "https://org23b93544.crm2.dynamics.com");
        assert_eq!(Ambiente::Prod.escopo(), "https://orgf261ae8e.crm2.dynamics.com/user_impersonation offline_access openid");
    }

    #[test]
    fn volta_com_codigo() {
        let v = ler_volta("GET /?code=0.AXo%2Dabc_def&state=st4te&session_state=x HTTP/1.1", "st4te");
        assert_eq!(v, Volta::Codigo("0.AXo-abc_def".into()));
        assert_eq!(format!("{v:?}"), "Codigo(***)");
    }

    #[test]
    fn volta_com_erro_guarda_so_os_codigos() {
        let v = ler_volta("GET /?error=access_denied&error_description=AADSTS65004%3A+User+ana%40betinhos.com+declined&state=s HTTP/1.1", "s");
        assert_eq!(v, Volta::Recusa { erro: "access_denied".into(), aadsts: Some("AADSTS65004".into()) });
        assert!(!format!("{v:?}").contains("ana"), "a descrição não vai para o log");
        let sem_codigo = ler_volta("GET /?error=server_error&error_description=falhou&state=s HTTP/1.1", "s");
        assert_eq!(sem_codigo, Volta::Recusa { erro: "server_error".into(), aadsts: None });
    }

    #[test]
    fn volta_sem_o_state_deste_login_e_ignorada() {
        assert_eq!(ler_volta("GET /?code=abc HTTP/1.1", "s"), Volta::Outra);
        assert_eq!(ler_volta("GET /?code=abc&state=outro HTTP/1.1", "s"), Volta::Outra);
        assert_eq!(ler_volta("GET /?error=access_denied HTTP/1.1", "s"), Volta::Outra, "um erro sem state não encerra o login");
        assert_eq!(ler_volta("GET /?error=access_denied&state=velho HTTP/1.1", "s"), Volta::Outra);
    }

    #[test]
    fn outras_requisicoes_sao_ignoradas() {
        assert_eq!(ler_volta("GET /favicon.ico HTTP/1.1", "y"), Volta::Outra);
        assert_eq!(ler_volta("GET / HTTP/1.1", "y"), Volta::Outra);
        assert_eq!(ler_volta("GET /outro?code=x&state=y HTTP/1.1", "y"), Volta::Outra);
        assert_eq!(ler_volta("POST /?code=x&state=y HTTP/1.1", "y"), Volta::Outra);
        assert_eq!(ler_volta("", "y"), Volta::Outra);
        assert_eq!(ler_volta("GET /?code=&state=y HTTP/1.1", "y"), Volta::Outra);
    }

    #[test]
    fn state_comparado_inteiro() {
        assert!(mesmo_state("abc", "abc"));
        assert!(!mesmo_state("abc", "abd"));
        assert!(!mesmo_state("abc", "abcd"));
        assert!(!mesmo_state("", "a"));
    }

    #[test]
    fn resposta_do_token_com_sucesso() {
        let t = ler_resposta_token(
            200,
            r#"{"token_type":"Bearer","scope":"x","expires_in":3599,"ext_expires_in":3599,"access_token":"AT","refresh_token":"RT","id_token":"ID"}"#,
        )
        .unwrap();
        assert_eq!(t.acesso, "AT");
        assert_eq!(t.refresh.as_deref(), Some("RT"));
        assert_eq!(t.expira_em, Duration::from_secs(3599));
        let dbg = format!("{t:?}");
        assert!(!dbg.contains("AT\"") && !dbg.contains("RT") && dbg.contains("***"));
    }

    #[test]
    fn resposta_do_token_sem_refresh_e_expires_em_texto() {
        let t = ler_resposta_token(200, r#"{"access_token":"AT","expires_in":"60"}"#).unwrap();
        assert_eq!(t.refresh, None);
        assert_eq!(t.expira_em, Duration::from_secs(60));
    }

    #[test]
    fn erros_do_token_classificados() {
        let invalid = r#"{"error":"invalid_grant","error_description":"AADSTS70008: expired"}"#;
        assert_eq!(ler_resposta_token(400, invalid), Err(Erro::LoginExpirado));
        assert_eq!(ler_resposta_token(400, r#"{"error":"interaction_required"}"#), Err(Erro::LoginExpirado));
        assert_eq!(ler_resposta_token(400, r#"{"error":"invalid_scope"}"#), Err(Erro::Resposta("token: invalid_scope".into())));
        assert_eq!(ler_resposta_token(503, r#"{"error":"temporarily_unavailable"}"#), Err(Erro::Http(503)));
        assert_eq!(ler_resposta_token(502, "<html>bad gateway</html>"), Err(Erro::Http(502)));
        assert_eq!(ler_resposta_token(200, "não é json"), Err(Erro::Resposta("token: JSON inválido".into())));
        assert_eq!(ler_resposta_token(200, r#"{"token_type":"Bearer"}"#), Err(Erro::Resposta("token: sem access_token".into())));
        assert_eq!(ler_resposta_token(404, "{}"), Err(Erro::Http(404)));
    }

    #[test]
    fn falhas_de_rede_viram_sem_rede() {
        assert_eq!(classificar_ureq(&ureq::Error::HostNotFound), Erro::SemRede);
        assert_eq!(classificar_ureq(&ureq::Error::ConnectionFailed), Erro::SemRede);
        assert_eq!(classificar_ureq(&ureq::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionReset))), Erro::SemRede);
        assert_eq!(classificar_ureq(&ureq::Error::StatusCode(500)), Erro::Http(500));
        assert_eq!(classificar_ureq(&ureq::Error::BadUri("x".into())), Erro::Resposta("falha HTTP".into()));
    }

    #[test]
    fn pagina_de_volta_em_portugues() {
        let ok = pagina(true);
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.contains("Pronto, pode fechar esta aba e voltar ao RenanDock."));
        let (cab, corpo) = ok.split_once("\r\n\r\n").unwrap();
        assert!(cab.contains(&format!("Content-Length: {}", corpo.len())));
        assert!(pagina(false).starts_with("HTTP/1.1 400"));
    }
}
