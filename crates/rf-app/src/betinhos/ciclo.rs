//! The 60-second cycle of the Sistema Betinhos notices: reads the Dataverse (`dataverse`), lets the rule (`regra`) decide, and posts
//! the notices as Windows toasts under their own AppUserModelID, `RenanDock.Betinhos` ("Betinhos"), so the bell, our pop-ups and the
//! per-app rules treat them as one program. A click opens the Sistema at the notice's destination.
//!
//! **Which process runs it.** The notices must go on for as long as the dock is open, and the dock is its own process
//! (`renandock.exe --dock`) that outlives the main one's windows; the main one may also be the only one (no dock). So both
//! [`candidatar`]: a thread waits for the named mutex [`DONO`] and only its owner runs the cycle. Exactly one cycle per Windows
//! session; when the owner's process ends, Windows hands the mutex (abandoned) to the next one waiting, which takes over.
//!
//! **How the page talks to it.** The page may be in another process, so they only share files in `%APPDATA%\RenanDock\betinhos\`:
//! the page writes the token (login) or deletes it (Sair) and the setting picks the environment; the owner follows both (the token's
//! modification time, the settings file) and publishes what it is doing in `situacao`. It runs only with a saved login; without one
//! nothing is queried. The state (watermarks, warned ids) lives in `<env>.estado`. The texts of the notices never reach the log.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::auth::{self, Ambiente, Erro, Sessao};
use super::dataverse::Cliente;
use super::regra::{self, Aviso, Estado, LinhaApp, LinhaPlanner};

/// The AppUserModelID the notices are posted under, and the name Windows shows for it.
const APP_ID: &str = "RenanDock.Betinhos";
const NOME: &str = "Betinhos";
/// The mutex whose owner runs the cycle. Per session (`Local\`); the files it follows are per user.
const DONO: &str = "Local\\RenanDock.Betinhos.ciclo";
/// Time between two cycles.
const INTERVALO: Duration = Duration::from_secs(60);
/// How often the owner looks at the token and the settings, so a login, a Sair or a switch is felt within a second.
const FATIA: Duration = Duration::from_secs(1);
/// `$top` of both queries, as in the Sistema.
const TOP: usize = 50;
/// Windows keeps a toast tag up to 64 characters.
const TAG_MAX: usize = 64;
/// The Sistema's own title, alone (the installed app) or after its pages' `<página> · `.
const TITULO_SISTEMA: &str = "Sistema Betinhos";
/// The browsers the Sistema runs in (a window of another program with the same title is not the Sistema).
const NAVEGADORES: [&str; 4] = ["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe"];

// ------------------------------------------------------------------ what the settings page reads and asks

/// What the "Betinhos" line of the settings says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Situacao {
    /// No saved login: nothing is queried.
    Desligado,
    /// A browser login is open, or the first cycle after it has not answered yet.
    Entrando,
    Conectado { ambiente: Ambiente },
    /// The refresh token no longer works: only a new login fixes it.
    LoginExpirado,
    /// No network or a server hiccup (5xx, 429): the next cycle tries again, silently.
    SemRede,
    /// Anything else (a 4xx, an unreadable answer, a login that did not finish). Short, never carries a token or a body.
    Erro(String),
}

impl Situacao {
    /// One line for the `situacao` file.
    fn para_texto(&self) -> String {
        match self {
            Situacao::Desligado => "desligado".into(),
            Situacao::Entrando => "entrando".into(),
            Situacao::Conectado { ambiente } => format!("conectado {}", ambiente.chave()),
            Situacao::LoginExpirado => "login_expirado".into(),
            Situacao::SemRede => "sem_rede".into(),
            Situacao::Erro(m) => format!("erro {}", m.replace(['\n', '\r'], " ")),
        }
    }

    fn de_texto(texto: &str) -> Option<Situacao> {
        let (palavra, resto) = texto.trim_end().split_once(' ').unwrap_or((texto.trim_end(), ""));
        Some(match palavra {
            "desligado" => Situacao::Desligado,
            "entrando" => Situacao::Entrando,
            "conectado" => Situacao::Conectado { ambiente: [Ambiente::Prod, Ambiente::Dev].into_iter().find(|a| a.chave() == resto)? },
            "login_expirado" => Situacao::LoginExpirado,
            "sem_rede" => Situacao::SemRede,
            "erro" => Situacao::Erro(resto.to_string()),
            _ => return None,
        })
    }
}

/// What this process's page asked for, until the owner's `situacao` catches up.
enum Pedido {
    Nenhum,
    Entrando,
    /// Show this until the owner publishes something newer than the instant (a login just saved, a Sair, a switch).
    Esperando(SystemTime, Situacao),
    Falhou(Situacao),
}

struct Login {
    /// Bumped by every `entrar`/`cancelar`/`sair`/`trocou`: a login that ends under another number is dropped, not saved.
    geracao: u64,
    pedido: Pedido,
}

static LOGIN: Mutex<Login> = Mutex::new(Login { geracao: 0, pedido: Pedido::Nenhum });

fn login() -> std::sync::MutexGuard<'static, Login> {
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The current situation, for the page (a tiny file read).
pub fn situacao() -> Situacao {
    let publicada = || {
        let caminho = super::arquivo("situacao")?;
        let quando = std::fs::metadata(&caminho).and_then(|m| m.modified()).ok()?;
        Some((Situacao::de_texto(&std::fs::read_to_string(caminho).ok()?)?, quando))
    };
    match &login().pedido {
        Pedido::Nenhum => publicada().map_or(Situacao::Desligado, |(s, _)| s),
        Pedido::Entrando => Situacao::Entrando,
        Pedido::Esperando(desde, s) => match publicada() {
            Some((p, quando)) if quando >= *desde => p,
            _ => s.clone(),
        },
        Pedido::Falhou(s) => s.clone(),
    }
}

/// Browser login for `ambiente` on a thread of its own. The token is saved under the lock and only if nothing (`cancelar`, `sair`,
/// `trocou`, another `entrar`) came after: a late login never brings back a token the user just threw away.
pub fn entrar(ambiente: Ambiente) {
    let geracao = {
        let mut l = login();
        l.geracao += 1;
        l.pedido = Pedido::Entrando;
        l.geracao
    };
    let r = std::thread::Builder::new().name("betinhos-login".into()).spawn(move || {
        let refresh = auth::entrar(ambiente, &|| login().geracao != geracao);
        let mut l = login();
        if l.geracao != geracao {
            return;
        }
        let desde = SystemTime::now();
        l.pedido = match refresh.and_then(|r| auth::guardar(ambiente, &r)) {
            Ok(()) => Pedido::Esperando(desde, Situacao::Entrando),
            Err(e) => Pedido::Falhou(situacao_do_erro(&e)),
        };
    });
    if r.is_err() {
        login().pedido = Pedido::Falhou(Situacao::Erro("não abriu o login".into()));
    }
}

/// Gives up the browser login that is open (its page stays in the browser, answering nothing).
pub fn cancelar() {
    let mut l = login();
    l.geracao += 1;
    l.pedido = Pedido::Nenhum;
}

/// Sair: forgets the login of `ambiente` (token), its state (the next login starts with a first load) and the "Betinhos" entry
/// Windows keeps for the notices. The owner sees the token gone and stops.
pub fn sair(ambiente: Ambiente) {
    let mut l = login();
    l.geracao += 1;
    l.pedido = Pedido::Esperando(SystemTime::now(), Situacao::Desligado);
    Sessao::sair(ambiente);
    apagar_estado(ambiente);
    if let Err(e) = rf_win::toast_post::unregister_app_id(APP_ID) {
        log::warn!("betinhos: não removeu o AppUserModelID ({e})");
    }
}

/// The environment is about to switch to `novo`: drops a login in progress and `novo`'s old state, so it starts with a first load
/// (what happened there while it was off is not warned).
pub fn trocou(novo: Ambiente) {
    let mut l = login();
    l.geracao += 1;
    l.pedido = Pedido::Esperando(SystemTime::now(), Situacao::Desligado);
    apagar_estado(novo);
}

// ------------------------------------------------------------------ the owner

/// Called once per process that keeps the dock going (the main one and the dock's): waits on a thread of its own to own [`DONO`],
/// then runs the cycle for as long as the process lives.
pub fn candidatar() {
    let r = std::thread::Builder::new().name("betinhos-dono".into()).spawn(|| {
        // held by this thread until the process ends
        let Some(_dono) = rf_win::single_instance::wait_to_own(DONO) else {
            log::warn!("betinhos: não obteve o mutex do ciclo");
            return;
        };
        laco();
    });
    if let Err(e) = r {
        log::warn!("betinhos: não iniciou o ciclo ({e})");
    }
}

/// The environment the settings file names, read again only when the file changes.
#[derive(Default)]
struct Escolha {
    modificado: Option<SystemTime>,
    ambiente: Option<Ambiente>,
}

impl Escolha {
    fn ambiente(&mut self) -> Ambiente {
        let modificado = crate::settings::path().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if self.ambiente.is_none() || modificado != self.modificado {
            // a file being written (None) keeps the last choice and is read again next time
            if let Some(s) = crate::settings::Settings::load_readonly() {
                self.ambiente = Some(super::ambiente_de(&s));
                self.modificado = modificado;
            }
        }
        self.ambiente.unwrap_or(Ambiente::Prod)
    }
}

/// The login being followed: its source (the Dataverse client holds the session) and its state.
struct Ativo {
    fonte: DataverseFonte,
    estado: Estado,
}

fn laco() {
    rf_win::toast_post::join_mta();
    let mut escolha = Escolha::default();
    let mut seguido: Option<(Ambiente, Option<SystemTime>)> = None;
    let mut ativo: Option<Ativo> = None;
    let mut publicada: Option<Situacao> = None;
    let mut proximo = Instant::now();
    loop {
        let ambiente = escolha.ambiente();
        let agora = (ambiente, auth::marca(ambiente));
        if seguido != Some(agora) {
            // a login, a Sair, a switch or a renewal by someone else: start over from the file
            seguido = Some(agora);
            ativo = Sessao::carregar(ambiente).map(|s| Ativo { fonte: DataverseFonte::new(Cliente::new(Arc::new(s))), estado: ler_estado(ambiente) });
            publicar(&mut publicada, if ativo.is_some() { Situacao::Entrando } else { Situacao::Desligado });
            if ativo.is_some() {
                if let Err(e) = rf_win::toast_post::register_app_id(APP_ID, NOME, None) {
                    log::warn!("betinhos: não registrou o AppUserModelID ({e})");
                }
                log::info!("betinhos: ciclo seguindo {}", ambiente.rotulo());
            }
            proximo = Instant::now();
        }
        if let Some(a) = &mut ativo
            && Instant::now() >= proximo
        {
            rodar(a, ambiente, &mut publicada);
            // the cycle's own renewal rewrote the file: still the same login
            seguido = Some((ambiente, a.fonte.cliente.sessao().marca()));
            proximo = Instant::now() + INTERVALO;
        }
        std::thread::sleep(FATIA);
    }
}

/// One cycle and its effects. Nothing is written or shown once the login it ran with is no longer the file's (a Sair or a new
/// login while it was querying); the state is checked once more after writing, since a Sair may delete it in between.
fn rodar(a: &mut Ativo, ambiente: Ambiente, publicada: &mut Option<Situacao>) {
    let antes = a.estado.clone();
    let r = passo(&mut a.estado, &mut a.fonte, sistema_aberto(), ambiente, agora_ms());
    let sessao = a.fonte.cliente.sessao().clone();
    if !sessao.vigente() {
        return;
    }
    if a.estado != antes {
        gravar_estado(ambiente, &a.estado);
        if !sessao.vigente() {
            apagar_estado(ambiente);
            return;
        }
    }
    publicar(publicada, r.situacao);
    if !r.avisos.is_empty() {
        log::info!("betinhos: {} aviso(s) novo(s): {:?}", r.avisos.len(), r.avisos.iter().map(|a| a.id.as_str()).collect::<Vec<_>>());
    }
    for aviso in &r.avisos {
        mostrar(ambiente, &aviso.id, &aviso.titulo, &aviso.corpo, &aviso.destino);
    }
    if r.avisar_login {
        mostrar(ambiente, "betinhos-login", "Betinhos: entre de novo", "O login com a Microsoft expirou. Abra Configurações > Betinhos e entre de novo.", "#/");
    }
}

/// Writes the `situacao` file when it changed (and always the first time, over what a previous owner left).
fn publicar(publicada: &mut Option<Situacao>, s: Situacao) {
    if publicada.as_ref() == Some(&s) {
        return;
    }
    let Some(caminho) = super::arquivo("situacao") else { return };
    if let Err(e) = super::gravar(&caminho, s.para_texto().as_bytes()) {
        log::warn!("betinhos: não publicou a situação: {}", e.kind());
    }
    *publicada = Some(s);
}

fn agora_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ------------------------------------------------------------------ the pure cycle

/// Where the rows come from. The real one is the Dataverse; the tests pass a fake.
pub trait Fonte {
    /// The signed-in Dataverse user (WhoAmI), whose the state is.
    fn usuario(&mut self) -> Result<String, Erro>;
    fn app(&mut self, inicio_ms: i64) -> Result<Vec<LinhaApp>, Erro>;
    fn planner(&mut self, inicio_ms: i64) -> Result<Vec<LinhaPlanner>, Erro>;
}

/// What one cycle produced.
#[derive(Debug, PartialEq, Eq)]
pub struct Resultado {
    /// To show now: empty when the Sistema is open (the state still advanced).
    pub avisos: Vec<Aviso>,
    pub situacao: Situacao,
    /// The "Betinhos: entre de novo" toast is due: the login just expired and it was not warned yet.
    pub avisar_login: bool,
}

/// One cycle: knows the user first (another user's state is a first load; no user, no `Conectado`), queries only the sources that
/// have a watermark (the first load queries nothing and only seeds them), runs the rule, advances `estado`. `estado.login_avisado`
/// remembers that the "sign in again" toast already went out, so an expiry warns once, across restarts too.
pub fn passo(estado: &mut Estado, fonte: &mut dyn Fonte, sistema_aberto: bool, ambiente: Ambiente, agora_ms: i64) -> Resultado {
    let (avisos, erro) = match fonte.usuario() {
        Ok(usuario) => {
            estado.do_usuario(&usuario);
            consultar(estado, fonte, agora_ms)
        }
        Err(e) => (Vec::new(), Some(e)),
    };
    let situacao = erro.as_ref().map_or(Situacao::Conectado { ambiente }, situacao_do_erro);
    let avisar_login = situacao == Situacao::LoginExpirado && !estado.login_avisado;
    match situacao {
        Situacao::LoginExpirado => estado.login_avisado = true,
        // a good cycle re-arms the warning for the next expiry
        Situacao::Conectado { .. } => estado.login_avisado = false,
        _ => {}
    }
    Resultado { avisos: if sistema_aberto { Vec::new() } else { avisos }, situacao, avisar_login }
}

/// The queries and the rule; the error is the worst of the two sources (an expired login outranks a passing failure).
fn consultar(estado: &mut Estado, fonte: &mut dyn Fonte, agora_ms: i64) -> (Vec<Aviso>, Option<Erro>) {
    let mut erro: Option<Erro> = None;
    let mut guardar = |e: Erro| {
        if erro.is_none() || e == Erro::LoginExpirado {
            erro = Some(e);
        }
    };
    let primeira = estado.primeira_carga();
    let app = match estado.inicio_app() {
        Some(inicio) if !primeira => fonte.app(inicio),
        _ => Ok(Vec::new()),
    };
    let planner = match estado.inicio_planner() {
        Some(inicio) if !primeira => fonte.planner(inicio),
        _ => Ok(Vec::new()),
    };
    let app = app.map_err(&mut guardar);
    let planner = planner.map_err(&mut guardar);
    let (avisos, novo) = regra::ciclo(estado, app, planner, agora_ms);
    *estado = novo;
    (avisos, erro)
}

fn situacao_do_erro(e: &Erro) -> Situacao {
    match e {
        Erro::SemRede => Situacao::SemRede,
        Erro::LoginExpirado => Situacao::LoginExpirado,
        Erro::Http(s) if *s >= 500 || *s == 429 => Situacao::SemRede,
        Erro::Http(s) => Situacao::Erro(format!("HTTP {s}")),
        // our own short texts (no token, no body)
        Erro::Resposta(m) | Erro::Login(m) => Situacao::Erro(m.chars().take(80).collect()),
    }
}

// ------------------------------------------------------------------ the Dataverse as a source

struct DataverseFonte {
    cliente: Cliente,
    usuario: Option<String>,
    /// `Some(None)`: asked and there is no active funcionário (the Planner source stays empty).
    funcionario: Option<Option<String>>,
    /// The Planner table has no `_cr40f_cotacao_value` here (a 400 once): stop asking for it.
    sem_cotacao: bool,
}

impl DataverseFonte {
    fn new(cliente: Cliente) -> DataverseFonte {
        DataverseFonte { cliente, usuario: None, funcionario: None, sem_cotacao: false }
    }

    fn funcionario(&mut self) -> Result<Option<String>, Erro> {
        if let Some(f) = &self.funcionario {
            return Ok(f.clone());
        }
        let usuario = self.usuario()?;
        let f = self.cliente.funcionario(&usuario)?;
        self.funcionario = Some(f.clone());
        Ok(f)
    }
}

impl Fonte for DataverseFonte {
    fn usuario(&mut self) -> Result<String, Erro> {
        if let Some(u) = &self.usuario {
            return Ok(u.clone());
        }
        let u = self.cliente.who_am_i()?;
        self.usuario = Some(u.clone());
        Ok(u)
    }

    fn app(&mut self, inicio_ms: i64) -> Result<Vec<LinhaApp>, Erro> {
        let usuario = self.usuario()?;
        let v = self.cliente.get_json(&consulta_app(&usuario, inicio_ms))?;
        linhas_app(&v)
    }

    fn planner(&mut self, inicio_ms: i64) -> Result<Vec<LinhaPlanner>, Erro> {
        let Some(funcionario) = self.funcionario()? else { return Ok(Vec::new()) };
        let v = if self.sem_cotacao {
            self.cliente.get_json(&consulta_planner(&funcionario, inicio_ms, false))?
        } else {
            match self.cliente.get_json(&consulta_planner(&funcionario, inicio_ms, true)) {
                // only "column does not exist" (400) turns the column off; network, 401 and 5xx try again next cycle
                Err(Erro::Http(400)) => {
                    self.sem_cotacao = true;
                    self.cliente.get_json(&consulta_planner(&funcionario, inicio_ms, false))?
                }
                outro => outro?,
            }
        };
        linhas_planner(&v)
    }
}

/// Same query as `lerAppNotifications` of the Sistema's `useNotificacoesDesktop.ts`. `usuario` is a cleaned GUID.
pub(crate) fn consulta_app(usuario: &str, inicio_ms: i64) -> String {
    format!(
        "appnotifications?$select=appnotificationid,title,body,createdon&$filter=_ownerid_value eq {usuario} and createdon gt {} and {}&$orderby=createdon desc&$top={TOP}",
        regra::iso_de_ms(inicio_ms),
        regra::filtro_titulos()
    )
}

/// Same query as `lerPlanner`, with or without the quote column.
pub(crate) fn consulta_planner(funcionario: &str, inicio_ms: i64, com_cotacao: bool) -> String {
    let cotacao = if com_cotacao { ",_cr40f_cotacao_value" } else { "" };
    format!(
        "cr40f_plannernotificacaos?$select=cr40f_plannernotificacaoid,cr40f_tipo,cr40f_titulo,cr40f_mensagem,cr40f_lidoem,createdon,_cr40f_tarefa_value{cotacao}&$filter=_cr40f_destinatario_value eq {funcionario} and statecode eq 0 and cr40f_lidoem eq null and createdon gt {} and {}&$orderby=createdon desc&$top={TOP}",
        regra::iso_de_ms(inicio_ms),
        regra::filtro_tipos()
    )
}

fn texto(linha: &serde_json::Value, campo: &str) -> Option<String> {
    linha.get(campo).and_then(|v| v.as_str()).map(str::to_string)
}

fn valor(v: &serde_json::Value) -> Result<&Vec<serde_json::Value>, Erro> {
    v.get("value").and_then(|l| l.as_array()).ok_or_else(|| Erro::Resposta("consulta sem value".into()))
}

/// Rows without an id or a `createdon` are dropped (nothing to dedupe or date them by).
pub(crate) fn linhas_app(v: &serde_json::Value) -> Result<Vec<LinhaApp>, Erro> {
    Ok(valor(v)?
        .iter()
        .filter_map(|l| {
            Some(LinhaApp { id: texto(l, "appnotificationid")?, title: texto(l, "title"), body: texto(l, "body"), createdon: texto(l, "createdon")? })
        })
        .collect())
}

pub(crate) fn linhas_planner(v: &serde_json::Value) -> Result<Vec<LinhaPlanner>, Erro> {
    Ok(valor(v)?
        .iter()
        .filter_map(|l| {
            Some(LinhaPlanner {
                id: texto(l, "cr40f_plannernotificacaoid")?,
                tipo: texto(l, "cr40f_tipo"),
                titulo: texto(l, "cr40f_titulo"),
                mensagem: texto(l, "cr40f_mensagem"),
                lidoem: texto(l, "cr40f_lidoem"),
                createdon: texto(l, "createdon")?,
                tarefa: texto(l, "_cr40f_tarefa_value"),
                cotacao: texto(l, "_cr40f_cotacao_value"),
            })
        })
        .collect())
}

// ------------------------------------------------------------------ toast and click

fn mostrar(ambiente: Ambiente, id: &str, titulo: &str, corpo: &str, destino: &str) {
    let tag = tag_curta(id);
    let launch = if destino.starts_with("#/") { destino } else { "#/geral" };
    let linhas = [corpo];
    let linhas: &[&str] = if corpo.trim().is_empty() { &[] } else { &linhas };
    let toast = rf_win::toast_post::Toast { tag: &tag, title: titulo, lines: linhas, launch, buttons: &[], stays: false };
    let r = rf_win::toast_post::show(APP_ID, &toast, move |arg| {
        let Some(url) = url_do_sistema(ambiente, &arg) else {
            log::warn!("betinhos: destino de clique recusado");
            return;
        };
        // not on Windows' activation thread: the shell call goes through the shell thread (`sta::call`)
        let _ = std::thread::Builder::new().name("betinhos-clique".into()).spawn(move || {
            if !matches!(rf_win::sta::call(Duration::from_secs(15), move || rf_win::shell::open(Path::new(&url))), Some(Ok(()))) {
                log::warn!("betinhos: não abriu o Sistema");
            }
        });
    });
    if let Err(e) = r {
        // notifications off for us, or Windows refused: the next cycle will not repeat it (the id is already marked as warned)
        log::info!("betinhos: toast {id} não mostrado ({e})");
    }
}

/// The toast tag: the notice's id, or a short hash of it when it would not fit Windows' 64 characters.
pub(crate) fn tag_curta(id: &str) -> String {
    if id.chars().count() <= TAG_MAX {
        return id.to_string();
    }
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    format!("betinhos-{:016x}", h.finish())
}

/// `<org>/WebResources/cr40f_SistemaBetinhos.html<destino>`; `None` unless the destination starts with `#/` (a click argument is
/// never trusted to be a link of ours).
pub(crate) fn url_do_sistema(ambiente: Ambiente, destino: &str) -> Option<String> {
    destino.starts_with("#/").then(|| format!("{}/WebResources/cr40f_SistemaBetinhos.html{destino}", ambiente.url()))
}

// ------------------------------------------------------------------ the Sistema's window

/// Whether a window title is the Sistema's: `Sistema Betinhos` (the installed app) or `<página> · Sistema Betinhos` (its pages),
/// alone or followed by what the browser adds (` - Microsoft Edge`, ` — Mozilla Firefox`, a profile name).
pub(crate) fn titulo_e_do_sistema(titulo: &str) -> bool {
    let e_o_sistema = |t: &str| t == TITULO_SISTEMA || t.ends_with(&format!(" · {TITULO_SISTEMA}"));
    e_o_sistema(titulo) || titulo.char_indices().any(|(i, _)| (titulo[i..].starts_with(" - ") || titulo[i..].starts_with(" — ")) && e_o_sistema(&titulo[..i]))
}

/// Whether a program (the file name of its exe) is one of the browsers the Sistema runs in.
pub(crate) fn e_navegador(exe: &str) -> bool {
    NAVEGADORES.contains(&exe.to_ascii_lowercase().as_str())
}

/// A visible browser window shows the Sistema. Only the tab in front names the window: with the Sistema in a tab behind another
/// (or an Edge title like "… e mais 2 páginas") it is not seen, and a notice the Sistema also shows may come twice.
fn sistema_aberto() -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    use windows::core::BOOL;

    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the address of the `Vec` on the caller's stack, alive during EnumWindows.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(hwnd, &mut buf);
                if n > 0 && titulo_e_do_sistema(&String::from_utf16_lossy(&buf[..n as usize])) {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    (*(lparam.0 as *mut Vec<u32>)).push(pid);
                }
            }
        }
        BOOL(1)
    }

    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: `pids` outlives EnumWindows, which calls back on this thread.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut Vec<u32> as isize));
    }
    pids.into_iter().any(|pid| {
        rf_win::tasklist::process_exe_path(pid).is_some_and(|p| p.file_name().is_some_and(|n| e_navegador(&n.to_string_lossy())))
    })
}

// ------------------------------------------------------------------ the state file

/// `%APPDATA%\RenanDock\betinhos\<env>.estado`, next to the token.
fn arquivo_estado(ambiente: Ambiente) -> Option<PathBuf> {
    super::arquivo(&format!("{}.estado", ambiente.chave()))
}

/// The saved state, or the empty one (first load) when there is none or it does not read.
fn ler_estado(ambiente: Ambiente) -> Estado {
    arquivo_estado(ambiente).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Estado::de_texto(&t)).unwrap_or_default()
}

fn gravar_estado(ambiente: Ambiente, estado: &Estado) {
    let Some(caminho) = arquivo_estado(ambiente) else { return };
    if let Err(e) = super::gravar(&caminho, estado.para_texto().as_bytes()) {
        log::warn!("betinhos: não gravou o estado ({}): {}", ambiente.rotulo(), e.kind());
    }
}

fn apagar_estado(ambiente: Ambiente) {
    if let Some(caminho) = arquivo_estado(ambiente) {
        let _ = std::fs::remove_file(caminho);
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AGORA: i64 = 1_797_000_000_000;

    const USUARIO: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";

    struct Falsa {
        usuario: Result<String, Erro>,
        app: Result<Vec<LinhaApp>, Erro>,
        planner: Result<Vec<LinhaPlanner>, Erro>,
        consultas: Vec<&'static str>,
    }
    impl Falsa {
        fn vazia() -> Falsa {
            Falsa { usuario: Ok(USUARIO.into()), app: Ok(Vec::new()), planner: Ok(Vec::new()), consultas: Vec::new() }
        }
    }
    impl Fonte for Falsa {
        fn usuario(&mut self) -> Result<String, Erro> {
            self.usuario.clone()
        }
        fn app(&mut self, _: i64) -> Result<Vec<LinhaApp>, Erro> {
            self.consultas.push("app");
            self.app.clone()
        }
        fn planner(&mut self, _: i64) -> Result<Vec<LinhaPlanner>, Erro> {
            self.consultas.push("planner");
            self.planner.clone()
        }
    }

    fn emergencial(id: &str, createdon_ms: i64) -> LinhaApp {
        LinhaApp { id: id.into(), title: Some("SERVIÇO EMERGENCIAL".into()), body: Some("ID: OS-123".into()), createdon: regra::iso_de_ms(createdon_ms) }
    }

    fn estado_semeado() -> Estado {
        Estado { usuario: Some(USUARIO.into()), marca_app: Some(AGORA - 600_000), marca_planner: Some(AGORA - 600_000), ..Estado::default() }
    }

    #[test]
    fn primeira_carga_nao_consulta_nem_avisa() {
        let mut estado = Estado::default();
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 1000)]);
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Dev, AGORA);
        assert!(r.avisos.is_empty());
        assert!(fonte.consultas.is_empty());
        assert!(estado.marca_app.is_some() && estado.marca_planner.is_some());
        assert_eq!(r.situacao, Situacao::Conectado { ambiente: Ambiente::Dev });
        assert_eq!(estado.usuario.as_deref(), Some(USUARIO));
    }

    #[test]
    fn sem_usuario_nao_conecta_nem_consulta() {
        let mut estado = estado_semeado();
        let mut fonte = Falsa::vazia();
        fonte.usuario = Err(Erro::SemRede);
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(r.situacao, Situacao::SemRede);
        assert!(fonte.consultas.is_empty());
        assert_eq!(estado, estado_semeado(), "nada avança sem saber de quem é o estado");
    }

    #[test]
    fn outro_usuario_comeca_do_zero() {
        let mut estado = Estado { avisados: vec!["velho".into()], login_avisado: true, ..estado_semeado() };
        let mut fonte = Falsa::vazia();
        fonte.usuario = Ok("00000000-0000-0000-0000-000000000002".into());
        fonte.app = Ok(vec![emergencial("a1", AGORA - 30_000)]);
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert!(r.avisos.is_empty() && fonte.consultas.is_empty(), "primeira carga do outro usuário: só semeia");
        assert_eq!(estado.usuario.as_deref(), Some("00000000-0000-0000-0000-000000000002"));
        assert!(estado.avisados.is_empty() && !estado.login_avisado);
    }

    #[test]
    fn aviso_novo_aparece_e_so_uma_vez() {
        let mut estado = estado_semeado();
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 30_000)]);
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(r.avisos.len(), 1);
        assert_eq!(r.avisos[0].id, "a1");
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert!(r.avisos.is_empty(), "a linha continua na consulta, mas já foi avisada");
    }

    #[test]
    fn sistema_aberto_nao_mostra_mas_avanca() {
        let mut estado = estado_semeado();
        let marca = estado.marca_app;
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 30_000)]);
        let r = passo(&mut estado, &mut fonte, true, Ambiente::Prod, AGORA);
        assert!(r.avisos.is_empty());
        assert!(estado.avisados.contains(&"a1".to_string()));
        assert!(estado.marca_app > marca);
        // closing the Sistema brings nothing old back
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert!(r.avisos.is_empty());
    }

    #[test]
    fn login_expirado_avisa_uma_vez() {
        let mut estado = estado_semeado();
        let antes = estado.clone();
        let mut fonte = Falsa::vazia();
        fonte.app = Err(Erro::LoginExpirado);
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(r.situacao, Situacao::LoginExpirado);
        assert!(r.avisar_login);
        assert_eq!(estado.marca_app, antes.marca_app, "falha não avança a marca");
        assert!(estado.login_avisado, "fica no estado gravado");
        // a restart reads the state back: still warned
        let mut estado = Estado::de_texto(&estado.para_texto()).unwrap();
        let r = passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert_eq!(r.situacao, Situacao::LoginExpirado);
        assert!(!r.avisar_login, "segundo ciclo expirado (mesmo depois de reiniciar) não repete o toast");
        // signed in again and expired again: warns again
        fonte.app = Ok(Vec::new());
        passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA + 120_000);
        fonte.app = Err(Erro::LoginExpirado);
        assert!(passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA + 180_000).avisar_login);
    }

    #[test]
    fn so_consulta_fonte_com_marca() {
        let mut estado = Estado { marca_planner: None, ..estado_semeado() };
        let mut fonte = Falsa::vazia();
        passo(&mut estado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(fonte.consultas, vec!["app"]);
    }

    #[test]
    fn erros_viram_situacao() {
        assert_eq!(situacao_do_erro(&Erro::SemRede), Situacao::SemRede);
        assert_eq!(situacao_do_erro(&Erro::Http(503)), Situacao::SemRede);
        assert_eq!(situacao_do_erro(&Erro::Http(429)), Situacao::SemRede);
        assert_eq!(situacao_do_erro(&Erro::Http(403)), Situacao::Erro("HTTP 403".into()));
        assert_eq!(situacao_do_erro(&Erro::Login("cancelado".into())), Situacao::Erro("cancelado".into()));
    }

    #[test]
    fn json_para_linhas_app() {
        let v = json!({"value":[
            {"appnotificationid":"a1","title":"SERVIÇO EMERGENCIAL","body":"ID: OS-1","createdon":"2026-12-12T10:00:00Z"},
            {"appnotificationid":"a2","title":null,"body":null,"createdon":"2026-12-12T10:01:00Z"},
            {"title":"sem id","createdon":"2026-12-12T10:02:00Z"}
        ]});
        let l = linhas_app(&v).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].title.as_deref(), Some("SERVIÇO EMERGENCIAL"));
        assert_eq!(l[1].title, None);
        assert_eq!(l[1].body, None);
        assert!(matches!(linhas_app(&json!({"erro":1})), Err(Erro::Resposta(_))));
    }

    #[test]
    fn json_para_linhas_planner_com_e_sem_cotacao() {
        let com = json!({"value":[{"cr40f_plannernotificacaoid":"p1","cr40f_tipo":"quote_urgent","cr40f_titulo":"Cotação","cr40f_mensagem":null,
            "cr40f_lidoem":null,"createdon":"2026-12-12T10:00:00Z","_cr40f_tarefa_value":null,"_cr40f_cotacao_value":"c1"}]});
        let sem = json!({"value":[{"cr40f_plannernotificacaoid":"p2","cr40f_tipo":"completion_request","cr40f_titulo":"T","cr40f_mensagem":"m",
            "cr40f_lidoem":null,"createdon":"2026-12-12T10:00:00Z","_cr40f_tarefa_value":"t1"}]});
        let c = linhas_planner(&com).unwrap();
        assert_eq!(c[0].cotacao.as_deref(), Some("c1"));
        assert_eq!(c[0].tarefa, None);
        assert_eq!(c[0].mensagem, None);
        let s = linhas_planner(&sem).unwrap();
        assert_eq!(s[0].cotacao, None);
        assert_eq!(s[0].tarefa.as_deref(), Some("t1"));
    }

    #[test]
    fn consultas_seguem_as_do_sistema() {
        let q = consulta_app("6f9619ff-8b86-d011-b42d-00c04fc964ff", AGORA);
        assert!(q.starts_with("appnotifications?$select=appnotificationid,title,body,createdon&$filter=_ownerid_value eq 6f9619ff"));
        assert!(q.contains(&format!("createdon gt {}", regra::iso_de_ms(AGORA))) && q.ends_with("&$orderby=createdon desc&$top=50"));
        let p = consulta_planner("f1", AGORA, true);
        assert!(p.contains(",_cr40f_cotacao_value&$filter=_cr40f_destinatario_value eq f1 and statecode eq 0 and cr40f_lidoem eq null"));
        assert!(!consulta_planner("f1", AGORA, false).contains("cotacao"));
    }

    #[test]
    fn titulo_do_sistema() {
        assert!(titulo_e_do_sistema("Sistema Betinhos"));
        assert!(titulo_e_do_sistema("Planner · Sistema Betinhos"));
        assert!(titulo_e_do_sistema("Planner · Sistema Betinhos - Microsoft Edge"));
        assert!(titulo_e_do_sistema("OS-123 - Detalhe · Sistema Betinhos - Pessoal - Microsoft Edge"));
        assert!(titulo_e_do_sistema("Sistema Betinhos — Mozilla Firefox"));
        assert!(!titulo_e_do_sistema("Planner - Sistema Betinhos - Microsoft Edge"), "sem o · não é página do Sistema");
        assert!(!titulo_e_do_sistema("Sistema Betinhos.xlsx - Excel"));
        assert!(!titulo_e_do_sistema("Notas sobre o Sistema Betinhos - Bloco de Notas"));
        assert!(!titulo_e_do_sistema("sistema betinhos"));
        assert!(!titulo_e_do_sistema(""));
    }

    #[test]
    fn so_navegador_conta() {
        assert!(e_navegador("msedge.exe") && e_navegador("Chrome.EXE") && e_navegador("firefox.exe") && e_navegador("brave.exe"));
        assert!(!e_navegador("EXCEL.EXE") && !e_navegador("notepad.exe") && !e_navegador("renandock.exe"));
    }

    #[test]
    fn situacao_vai_e_volta_pelo_arquivo() {
        for s in [
            Situacao::Desligado,
            Situacao::Entrando,
            Situacao::Conectado { ambiente: Ambiente::Prod },
            Situacao::Conectado { ambiente: Ambiente::Dev },
            Situacao::LoginExpirado,
            Situacao::SemRede,
            Situacao::Erro("HTTP 403".into()),
        ] {
            assert_eq!(Situacao::de_texto(&s.para_texto()), Some(s.clone()), "{s:?}");
        }
        assert_eq!(Situacao::de_texto(&Situacao::Erro("a\nb".into()).para_texto()), Some(Situacao::Erro("a b".into())));
        assert_eq!(Situacao::de_texto("conectado hml"), None);
        assert_eq!(Situacao::de_texto(""), None);
    }

    #[test]
    fn url_do_clique() {
        assert_eq!(
            url_do_sistema(Ambiente::Dev, "#/geral?q=OS-123").as_deref(),
            Some("https://org23b93544.crm2.dynamics.com/WebResources/cr40f_SistemaBetinhos.html#/geral?q=OS-123")
        );
        assert_eq!(url_do_sistema(Ambiente::Prod, "#/planner").as_deref(), Some("https://orgf261ae8e.crm2.dynamics.com/WebResources/cr40f_SistemaBetinhos.html#/planner"));
        assert_eq!(url_do_sistema(Ambiente::Prod, "https://evil.example"), None);
        assert_eq!(url_do_sistema(Ambiente::Prod, "ferry:open:x"), None);
        assert_eq!(url_do_sistema(Ambiente::Prod, ""), None);
    }

    #[test]
    fn tag_curta_respeita_o_limite() {
        assert_eq!(tag_curta("abc"), "abc");
        let longo = "x".repeat(200);
        let t = tag_curta(&longo);
        assert!(t.chars().count() <= TAG_MAX);
        assert_eq!(t, tag_curta(&longo), "estável");
        assert_ne!(t, tag_curta(&"y".repeat(200)));
    }
}
