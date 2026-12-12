//! The 60-second cycle of the Sistema Betinhos notices: reads the Dataverse (`dataverse`), lets the rule (`regra`) decide, and posts
//! the notices as Windows toasts under their own AppUserModelID, `RenanDock.Betinhos` ("Betinhos"), so the bell, our pop-ups and the
//! per-app rules treat them as one program. A click opens the Sistema at the notice's destination.
//!
//! One worker thread per login, never the UI's. It only runs with a saved login (`Sessao::carregar`); without one nothing is queried.
//! The state (watermarks and warned ids) lives in `%APPDATA%\RenanDock\betinhos\<env>.estado`, next to the token and outside
//! `%LOCALAPPDATA%\renandock`, which Velopack's setup wipes. The texts of the notices never reach the log: only ids and counts.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::auth::{Ambiente, Erro, Sessao};
use super::dataverse::Cliente;
use super::regra::{self, Aviso, Estado, LinhaApp, LinhaPlanner};

/// The AppUserModelID the notices are posted under, and the name Windows shows for it.
const APP_ID: &str = "RenanDock.Betinhos";
const NOME: &str = "Betinhos";
/// Time between two cycles.
const INTERVALO: Duration = Duration::from_secs(60);
/// The wait is cut in slices so `desligar` is felt within a second.
const FATIA: Duration = Duration::from_secs(1);
/// `$top` of both queries, as in the Sistema.
const TOP: usize = 50;
/// Windows keeps a toast tag up to 64 characters.
const TAG_MAX: usize = 64;
/// Part of the title of the Sistema's window (the PWA or a browser tab).
const TITULO_SISTEMA: &str = "Sistema Betinhos";

// ------------------------------------------------------------------ what the settings page reads

/// What the "Betinhos" line of the settings says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Situacao {
    /// No saved login, or switched off: nothing is queried.
    Desligado,
    /// A browser login is open (`entrar`), or the first cycle after turning on has not answered yet.
    Entrando,
    Conectado { ambiente: Ambiente },
    /// The refresh token no longer works: only `entrar` fixes it.
    LoginExpirado,
    /// No network or a server hiccup (5xx, 429): the next cycle tries again, silently.
    SemRede,
    /// Anything else (a 4xx, an unreadable answer, a login that did not finish). Short, never carries a token or a body.
    Erro(String),
}

struct Controle {
    /// Bumped by every `ligar`/`desligar`/`entrar`: a worker whose number is no longer the current one stops.
    geracao: u64,
    situacao: Situacao,
}

static CONTROLE: Mutex<Controle> = Mutex::new(Controle { geracao: 0, situacao: Situacao::Desligado });

fn controle() -> std::sync::MutexGuard<'static, Controle> {
    CONTROLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The current situation (cheap; the settings page may call it on every frame).
pub fn situacao() -> Situacao {
    controle().situacao.clone()
}

/// Called at startup: turns the cycle on for the first environment that has a saved login (PROD first), else stays off.
pub fn iniciar() {
    for ambiente in [Ambiente::Prod, Ambiente::Dev] {
        if ligar(ambiente) {
            return;
        }
    }
}

/// Starts the cycle of `ambiente` with its saved login (replacing a running one). `false`, and `Desligado`, without a saved login.
pub fn ligar(ambiente: Ambiente) -> bool {
    match Sessao::carregar(ambiente) {
        Some(sessao) => {
            iniciar_com(std::sync::Arc::new(sessao));
            true
        }
        None => {
            let mut c = controle();
            c.geracao += 1;
            c.situacao = Situacao::Desligado;
            false
        }
    }
}

/// Stops the cycle. The saved login stays (`Sessao::sair` forgets it).
pub fn desligar() {
    let mut c = controle();
    c.geracao += 1;
    c.situacao = Situacao::Desligado;
}

/// Browser login for `ambiente` on a thread of its own; on success the cycle starts. `Entrando` until it ends; a failed or cancelled
/// login ends as `Erro`.
pub fn entrar(ambiente: Ambiente) {
    let geracao = {
        let mut c = controle();
        c.geracao += 1;
        c.situacao = Situacao::Entrando;
        c.geracao
    };
    let r = std::thread::Builder::new().name("betinhos-login".into()).spawn(move || match Sessao::entrar(ambiente) {
        Ok(sessao) => {
            // a `desligar` or another `entrar` while the browser was open wins over this login
            if controle().geracao == geracao {
                iniciar_com(std::sync::Arc::new(sessao));
            }
        }
        Err(e) => {
            let mut c = controle();
            if c.geracao == geracao {
                c.situacao = situacao_do_erro(&e);
            }
        }
    });
    if r.is_err() {
        controle().situacao = Situacao::Erro("não abriu o login".into());
    }
}

fn iniciar_com(sessao: std::sync::Arc<Sessao>) {
    let ambiente = sessao.ambiente();
    let geracao = {
        let mut c = controle();
        c.geracao += 1;
        c.situacao = Situacao::Entrando;
        c.geracao
    };
    if let Err(e) = rf_win::toast_post::register_app_id(APP_ID, NOME, None) {
        log::warn!("betinhos: não registrou o AppUserModelID ({e})");
    }
    let r = std::thread::Builder::new().name("betinhos-ciclo".into()).spawn(move || laco(sessao, ambiente, geracao));
    if r.is_err() {
        controle().situacao = Situacao::Erro("não iniciou o ciclo".into());
    }
}

// ------------------------------------------------------------------ the pure cycle

/// Where the rows come from. The real one is the Dataverse; the tests pass a fake.
pub trait Fonte {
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

/// One cycle: queries only the sources that have a watermark (the first load queries nothing and only seeds them), runs the rule,
/// advances `estado`. `login_avisado` remembers that the "sign in again" toast already went out, so an expiry warns once.
pub fn passo(estado: &mut Estado, login_avisado: &mut bool, fonte: &mut dyn Fonte, sistema_aberto: bool, ambiente: Ambiente, agora_ms: i64) -> Resultado {
    let mut erro: Option<Erro> = None;
    let mut guardar = |e: Erro| {
        // an expired login outranks a passing failure
        if erro.is_none() || e == Erro::LoginExpirado {
            erro = Some(e);
        }
    };
    let (app, planner) = if estado.primeira_carga() {
        (Ok(Vec::new()), Ok(Vec::new()))
    } else {
        let app = match estado.inicio_app() {
            Some(inicio) => fonte.app(inicio),
            None => Ok(Vec::new()),
        };
        let planner = match estado.inicio_planner() {
            Some(inicio) => fonte.planner(inicio),
            None => Ok(Vec::new()),
        };
        (app, planner)
    };
    let app = app.map_err(&mut guardar);
    let planner = planner.map_err(&mut guardar);
    let (avisos, novo) = regra::ciclo(estado, app, planner, agora_ms);
    *estado = novo;

    let situacao = match &erro {
        None => Situacao::Conectado { ambiente },
        Some(e) => situacao_do_erro(e),
    };
    let expirado = situacao == Situacao::LoginExpirado;
    let avisar_login = expirado && !*login_avisado;
    // a good cycle re-arms the warning for the next expiry
    *login_avisado = expirado;
    Resultado { avisos: if sistema_aberto { Vec::new() } else { avisos }, situacao, avisar_login }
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
    fn usuario(&mut self) -> Result<String, Erro> {
        if let Some(u) = &self.usuario {
            return Ok(u.clone());
        }
        let u = self.cliente.who_am_i()?;
        self.usuario = Some(u.clone());
        Ok(u)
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

// ------------------------------------------------------------------ the loop

fn agora_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn laco(sessao: std::sync::Arc<Sessao>, ambiente: Ambiente, geracao: u64) {
    rf_win::toast_post::join_mta();
    let mut fonte = DataverseFonte { cliente: Cliente::new(sessao), usuario: None, funcionario: None, sem_cotacao: false };
    let mut estado = ler_estado(ambiente);
    let mut login_avisado = false;
    log::info!("betinhos: ciclo iniciado ({})", ambiente.rotulo());
    loop {
        if controle().geracao != geracao {
            break;
        }
        let aberto = sistema_aberto();
        let antes = estado.clone();
        let r = passo(&mut estado, &mut login_avisado, &mut fonte, aberto, ambiente, agora_ms());
        {
            // a `desligar` during the cycle must not be overwritten by its late result
            let mut c = controle();
            if c.geracao != geracao {
                break;
            }
            c.situacao = r.situacao.clone();
        }
        if estado != antes {
            gravar_estado(ambiente, &estado);
        }
        if !r.avisos.is_empty() {
            log::info!("betinhos: {} aviso(s) novo(s): {:?}", r.avisos.len(), r.avisos.iter().map(|a| a.id.as_str()).collect::<Vec<_>>());
        }
        for aviso in &r.avisos {
            mostrar(ambiente, &aviso.id, &aviso.titulo, &aviso.corpo, &aviso.destino);
        }
        if r.avisar_login {
            mostrar(ambiente, "betinhos-login", "Betinhos: entre de novo", "O login com a Microsoft expirou. Abra Configurações > Betinhos e entre de novo.", "#/");
        }
        let mut esperado = Duration::ZERO;
        while esperado < INTERVALO {
            std::thread::sleep(FATIA);
            esperado += FATIA;
            if controle().geracao != geracao {
                return;
            }
        }
    }
}

// ------------------------------------------------------------------ toast and click

fn mostrar(ambiente: Ambiente, id: &str, titulo: &str, corpo: &str, destino: &str) {
    let tag = tag_curta(id);
    let launch = if destino.starts_with("#/") { destino } else { "#/geral" };
    let linhas = [corpo];
    let linhas: &[&str] = if corpo.trim().is_empty() { &[] } else { &linhas };
    let toast = rf_win::toast_post::Toast { tag: &tag, title: titulo, lines: linhas, launch, buttons: &[], stays: false };
    let r = rf_win::toast_post::show(APP_ID, &toast, move |arg| match url_do_sistema(ambiente, &arg) {
        Some(url) => {
            if rf_win::shell::open(std::path::Path::new(&url)).is_err() {
                log::warn!("betinhos: não abriu o Sistema");
            }
        }
        None => log::warn!("betinhos: destino de clique recusado"),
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

/// Whether a window title is the Sistema's (the installed PWA, or a browser tab titled by the page).
pub(crate) fn titulo_e_do_sistema(titulo: &str) -> bool {
    titulo.to_lowercase().contains(&TITULO_SISTEMA.to_lowercase())
}

#[cfg(windows)]
fn sistema_aberto() -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
    use windows::core::BOOL;

    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the address of the `bool` on the caller's stack, alive during EnumWindows.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(hwnd, &mut buf);
                if n > 0 && titulo_e_do_sistema(&String::from_utf16_lossy(&buf[..n as usize])) {
                    *(lparam.0 as *mut bool) = true;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }

    let mut achou = false;
    // SAFETY: `achou` outlives EnumWindows, which calls back on this thread; the callback only reads window titles.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut achou as *mut bool as isize));
    }
    achou
}

#[cfg(not(windows))]
fn sistema_aberto() -> bool {
    false
}

// ------------------------------------------------------------------ the state file

/// `%APPDATA%\RenanDock\betinhos\<env>.estado`, next to the token (same folder logic as `auth`).
fn arquivo_estado(ambiente: Ambiente) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("RenanDock").join("betinhos").join(format!("{}.estado", ambiente.chave())))
}

/// The saved state, or the empty one (first load) when there is none or it does not read.
fn ler_estado(ambiente: Ambiente) -> Estado {
    arquivo_estado(ambiente).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Estado::de_texto(&t)).unwrap_or_default()
}

/// Writes through a temporary file and a rename, so a crash leaves the old state and not half of a new one.
fn gravar_estado(ambiente: Ambiente, estado: &Estado) {
    let Some(caminho) = arquivo_estado(ambiente) else { return };
    let Some(pasta) = caminho.parent() else { return };
    let temporario = caminho.with_extension("estado.tmp");
    let ok = std::fs::create_dir_all(pasta).and_then(|()| std::fs::write(&temporario, estado.para_texto())).and_then(|()| std::fs::rename(&temporario, &caminho));
    if let Err(e) = ok {
        log::warn!("betinhos: não gravou o estado ({}): {}", ambiente.rotulo(), e.kind());
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AGORA: i64 = 1_797_000_000_000;

    struct Falsa {
        app: Result<Vec<LinhaApp>, Erro>,
        planner: Result<Vec<LinhaPlanner>, Erro>,
        consultas: Vec<&'static str>,
    }
    impl Falsa {
        fn vazia() -> Falsa {
            Falsa { app: Ok(Vec::new()), planner: Ok(Vec::new()), consultas: Vec::new() }
        }
    }
    impl Fonte for Falsa {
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
        Estado { marca_app: Some(AGORA - 600_000), marca_planner: Some(AGORA - 600_000), avisados: Vec::new() }
    }

    #[test]
    fn primeira_carga_nao_consulta_nem_avisa() {
        let mut estado = Estado::default();
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 1000)]);
        let mut avisado = false;
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Dev, AGORA);
        assert!(r.avisos.is_empty());
        assert!(fonte.consultas.is_empty());
        assert!(estado.marca_app.is_some() && estado.marca_planner.is_some());
        assert_eq!(r.situacao, Situacao::Conectado { ambiente: Ambiente::Dev });
    }

    #[test]
    fn aviso_novo_aparece_e_so_uma_vez() {
        let mut estado = estado_semeado();
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 30_000)]);
        let mut avisado = false;
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(r.avisos.len(), 1);
        assert_eq!(r.avisos[0].id, "a1");
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert!(r.avisos.is_empty(), "a linha continua na consulta, mas já foi avisada");
    }

    #[test]
    fn sistema_aberto_nao_mostra_mas_avanca() {
        let mut estado = estado_semeado();
        let marca = estado.marca_app;
        let mut fonte = Falsa::vazia();
        fonte.app = Ok(vec![emergencial("a1", AGORA - 30_000)]);
        let mut avisado = false;
        let r = passo(&mut estado, &mut avisado, &mut fonte, true, Ambiente::Prod, AGORA);
        assert!(r.avisos.is_empty());
        assert!(estado.avisados.contains(&"a1".to_string()));
        assert!(estado.marca_app > marca);
        // closing the Sistema brings nothing old back
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert!(r.avisos.is_empty());
    }

    #[test]
    fn login_expirado_avisa_uma_vez() {
        let mut estado = estado_semeado();
        let antes = estado.clone();
        let mut fonte = Falsa::vazia();
        fonte.app = Err(Erro::LoginExpirado);
        let mut avisado = false;
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA);
        assert_eq!(r.situacao, Situacao::LoginExpirado);
        assert!(r.avisar_login);
        assert_eq!(estado.marca_app, antes.marca_app, "falha não avança a marca");
        let r = passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA + 60_000);
        assert_eq!(r.situacao, Situacao::LoginExpirado);
        assert!(!r.avisar_login, "segundo ciclo expirado não repete o toast");
        // signed in again and expired again: warns again
        fonte.app = Ok(Vec::new());
        passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA + 120_000);
        fonte.app = Err(Erro::LoginExpirado);
        assert!(passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA + 180_000).avisar_login);
    }

    #[test]
    fn so_consulta_fonte_com_marca() {
        let mut estado = Estado { marca_app: Some(AGORA - 600_000), marca_planner: None, avisados: Vec::new() };
        let mut fonte = Falsa::vazia();
        let mut avisado = false;
        passo(&mut estado, &mut avisado, &mut fonte, false, Ambiente::Prod, AGORA);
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
        assert!(titulo_e_do_sistema("Planner - Sistema Betinhos - Microsoft Edge"));
        assert!(titulo_e_do_sistema("sistema betinhos"));
        assert!(!titulo_e_do_sistema("Betinhos - Excel"));
        assert!(!titulo_e_do_sistema(""));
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
