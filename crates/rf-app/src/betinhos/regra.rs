//! The Sistema Betinhos' rule for "what becomes a Windows notice", ported from `apps/shell/src/app/notificacoesDesktop/dominio.ts`
//! and from `executarCiclo` in `useNotificacoesDesktop.ts` (Betinhos-Sistema, `develop`). Same filters, same destinations, same
//! watermark and de-duplication, so the dock warns exactly as the Sistema does. The user-facing texts are the original pt-BR ones.
//!
//! Pure on purpose: only `std`, no network, no clock, no disk, no `crate::`/`super::` paths. Time is milliseconds since the Unix
//! epoch (UTC, `i64`), the dates Dataverse sends (`2026-12-11T19:30:05Z`) go through the small parser below, and the cycle is a
//! function from (state, rows of both sources, now) to (notices, new state). That keeps it testable off Windows.
//!
//! The texts of the notices are the user's private data: no `Debug` here prints them (see the impls for `Aviso` and the rows).

use std::collections::HashSet;
use std::fmt;

// ------------------------------------------------------------------ rule constants

/// `appnotification` titles that become a notice (the Sistema's decision of 2026-12-11). `Nova tarefa:` comes with the task's title
/// after it, so it is a prefix, below.
const TITULO_MENCAO: &str = "Você foi mencionado";
pub const TITULOS_APP_EXATOS: [&str; 5] = [
    "SERVIÇO EMERGENCIAL",
    "INCLUSÃO DO DIA POSTERIOR",
    "Serviço sem motorista designado",
    "Serviço não visualizado pelo motorista",
    TITULO_MENCAO,
];
pub const TITULO_APP_PREFIXO: &str = "Nova tarefa:";

/// Only these Planner types: mention and assignment already arrive through the `appnotification`.
pub const TIPOS_PLANNER: [&str; 2] = ["quote_urgent", "completion_request"];

/// The look-back of a query: a row saved with a `createdon` before the watermark but confirmed after it (slow flow, same second)
/// is still caught. The ids already warned keep it from repeating.
pub const FOLGA_CONSULTA_MS: i64 = 120_000;
/// A notice older than this is dropped (a PC that woke up from sleep).
pub const IDADE_MAXIMA_MS: i64 = 15 * 60_000;
/// Notices per cycle; the surplus becomes one summary notice.
pub const MAX_POR_CICLO: usize = 5;
/// How many warned ids are kept (the most recent ones).
pub const LIMITE_AVISADOS: usize = 200;

// ------------------------------------------------------------------ rows and notices

/// A row of `appnotification` (the Power Apps notification) of the signed-in user. `createdon` stays as Dataverse sent it.
#[derive(Clone, PartialEq, Eq)]
pub struct LinhaApp {
    pub id: String,
    pub title: Option<String>,
    pub body: Option<String>,
    pub createdon: String,
}

/// A row of `cr40f_plannernotificacao` (the Planner's bell).
#[derive(Clone, PartialEq, Eq)]
pub struct LinhaPlanner {
    pub id: String,
    pub tipo: Option<String>,
    pub titulo: Option<String>,
    pub mensagem: Option<String>,
    pub lidoem: Option<String>,
    pub createdon: String,
    /// `_cr40f_tarefa_value`
    pub tarefa: Option<String>,
    /// `_cr40f_cotacao_value`
    pub cotacao: Option<String>,
}

fn chars(texto: &Option<String>) -> usize {
    texto.as_deref().map_or(0, |t| t.chars().count())
}

impl fmt::Debug for LinhaApp {
    /// Never the texts: a stray `{:?}` in a log must not carry the user's notifications.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinhaApp #{} (title {} chars, body {} chars)", self.id, chars(&self.title), chars(&self.body))
    }
}

impl fmt::Debug for LinhaPlanner {
    /// Never the texts, same as `LinhaApp`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinhaPlanner #{} (title {} chars, message {} chars)", self.id, chars(&self.titulo), chars(&self.mensagem))
    }
}

/// What the dock shows. `id` is the notice's identity (the toast tag): the same id twice is one notice.
#[derive(Clone, PartialEq, Eq)]
pub struct Aviso {
    pub id: String,
    pub titulo: String,
    pub corpo: String,
    /// The Sistema's hash (`#/...`) opened by the click.
    pub destino: String,
    pub createdon_ms: i64,
}

impl fmt::Debug for Aviso {
    /// Never the texts, like `rf_win::toasts::Toast`: only the id and the sizes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Aviso #{} (title {} chars, body {} chars)", self.id, self.titulo.chars().count(), self.corpo.chars().count())
    }
}

// ------------------------------------------------------------------ time (UTC ms)

/// Days since 1970-01-01 of a civil date (proleptic Gregorian; Howard Hinnant's algorithm).
fn dias_desde_epoca(ano: i64, mes: i64, dia: i64) -> i64 {
    let ano = if mes <= 2 { ano - 1 } else { ano };
    let era = ano.div_euclid(400);
    let yoe = ano - era * 400;
    let doy = (153 * (if mes > 2 { mes - 3 } else { mes + 9 }) + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of `dias_desde_epoca`: (year, month, day).
fn data_civil(dias: i64) -> (i64, i64, i64) {
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dia = doy - (153 * mp + 2) / 5 + 1;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if mes <= 2 { 1 } else { 0 }, mes, dia)
}

/// `n` ASCII digits at `s[pos..]` as a number; `None` when they are not all digits.
fn digitos(s: &[u8], pos: usize, n: usize) -> Option<i64> {
    let parte = s.get(pos..pos + n)?;
    if !parte.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(parte.iter().fold(0, |acc, d| acc * 10 + i64::from(d - b'0')))
}

/// An ISO 8601 date as Dataverse writes it (`2026-12-11T19:30:05Z`, with optional fraction or `+hh:mm` offset; a date alone is
/// midnight; no offset means UTC) into ms since the epoch. `None` when it is not a valid date.
pub fn parse_iso_ms(texto: &str) -> Option<i64> {
    let s = texto.trim().as_bytes();
    let ano = digitos(s, 0, 4)?;
    if s.get(4) != Some(&b'-') || s.get(7) != Some(&b'-') {
        return None;
    }
    let mes = digitos(s, 5, 2)?;
    let dia = digitos(s, 8, 2)?;
    let bissexto = (ano % 4 == 0 && ano % 100 != 0) || ano % 400 == 0;
    let dias_do_mes = match mes {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(bissexto),
        _ => return None,
    };
    if dia < 1 || dia > dias_do_mes {
        return None;
    }
    let (mut hora, mut minuto, mut segundo, mut fracao_ms) = (0, 0, 0, 0);
    let mut pos = 10;
    let mut deslocamento_min = 0;
    if matches!(s.get(pos), Some(b'T' | b't' | b' ')) {
        hora = digitos(s, pos + 1, 2)?;
        if s.get(pos + 3) != Some(&b':') {
            return None;
        }
        minuto = digitos(s, pos + 4, 2)?;
        pos += 6;
        if s.get(pos) == Some(&b':') {
            segundo = digitos(s, pos + 1, 2)?;
            pos += 3;
            if s.get(pos) == Some(&b'.') {
                pos += 1;
                let inicio = pos;
                while s.get(pos).is_some_and(u8::is_ascii_digit) {
                    pos += 1;
                }
                if pos == inicio {
                    return None;
                }
                // Milliseconds only: the first three digits, padded.
                let mut ms = 0;
                for i in 0..3 {
                    let d = if inicio + i < pos { i64::from(s[inicio + i] - b'0') } else { 0 };
                    ms = ms * 10 + d;
                }
                fracao_ms = ms;
            }
        }
        if hora > 23 || minuto > 59 || segundo > 59 {
            return None;
        }
        match s.get(pos) {
            None => {}
            Some(b'Z' | b'z') => pos += 1,
            Some(&sinal @ (b'+' | b'-')) => {
                let hh = digitos(s, pos + 1, 2)?;
                let (mm, usado) = if s.get(pos + 3) == Some(&b':') { (digitos(s, pos + 4, 2)?, 6) } else { (digitos(s, pos + 3, 2)?, 5) };
                if hh > 23 || mm > 59 {
                    return None;
                }
                deslocamento_min = (hh * 60 + mm) * if sinal == b'+' { 1 } else { -1 };
                pos += usado;
            }
            Some(_) => return None,
        }
    }
    if pos != s.len() {
        return None;
    }
    let dias = dias_desde_epoca(ano, mes, dia);
    Some(((dias * 24 + hora) * 60 + minuto - deslocamento_min) * 60_000 + segundo * 1_000 + fracao_ms)
}

/// Instant of creation in ms (0 when invalid), like the Sistema's `ms`.
fn ms(iso: &str) -> i64 {
    parse_iso_ms(iso).unwrap_or(0)
}

/// ms since the epoch as `2026-12-11T19:30:05.000Z` (what `toISOString` writes), for the `createdon gt …` of a query.
pub fn iso_de_ms(ms: i64) -> String {
    let dias = ms.div_euclid(86_400_000);
    let resto = ms.rem_euclid(86_400_000);
    let (ano, mes, dia) = data_civil(dias);
    format!(
        "{ano:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}.{:03}Z",
        resto / 3_600_000,
        resto / 60_000 % 60,
        resto / 1_000 % 60,
        resto % 1_000
    )
}

// ------------------------------------------------------------------ filters and destinations

fn normalizar(texto: &str) -> String {
    texto.trim().to_lowercase()
}

/// Whether an `appnotification` title becomes a notice (exact titles, or the `Nova tarefa:` prefix), ignoring case and edges.
pub fn titulo_de_interesse(title: Option<&str>) -> bool {
    let t = normalizar(title.unwrap_or(""));
    !t.is_empty() && (TITULOS_APP_EXATOS.iter().any(|exato| normalizar(exato) == t) || t.starts_with(&normalizar(TITULO_APP_PREFIXO)))
}

/// Whether a Planner type becomes a notice (exact match, as in the Sistema).
pub fn tipo_planner_de_interesse(tipo: Option<&str>) -> bool {
    tipo.is_some_and(|t| TIPOS_PLANNER.contains(&t))
}

/// `OS-14839` from a body ("ID: OS-14839", "O serviço OS-14483 (...)"), upper-cased; the first one that shows up. It is the
/// Sistema's `/\bOS-\d+\b/i`: `OS-` not glued to a word character before, digits, and no word character right after.
pub fn numero_os(corpo: Option<&str>) -> Option<String> {
    let b = corpo?.as_bytes();
    // A JS `\w` (no `u` flag) is ASCII only; any non-ASCII byte is a boundary.
    let palavra = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut i = 0;
    while i + 3 < b.len() {
        if b[i..i + 3].eq_ignore_ascii_case(b"os-") && (i == 0 || !palavra(b[i - 1])) {
            let fim = b[i + 3..].iter().position(|c| !c.is_ascii_digit()).map_or(b.len(), |p| i + 3 + p);
            if fim > i + 3 && (fim == b.len() || !palavra(b[fim])) {
                return Some(format!("OS-{}", String::from_utf8_lossy(&b[i + 3..fim])));
            }
        }
        i += 1;
    }
    None
}

/// `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` as percent-encoded UTF-8 (upper-case hex).
fn codificar_uri(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len());
    for &byte in texto.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            saida.push(char::from(byte));
        } else {
            saida.push_str(&format!("%{byte:02X}"));
        }
    }
    saida
}

/// Service: the Geral list filtered by the OS (`q`); without an OS it falls to `#/geral`.
pub fn destino_servico(os: Option<&str>) -> String {
    match os {
        Some(os) if !os.is_empty() => format!("#/geral?q={}", codificar_uri(os)),
        _ => "#/geral".to_string(),
    }
}

pub fn destino_tarefa(task_id: &str) -> String {
    format!("#/planner?view=board&taskId={}", codificar_uri(task_id))
}

pub fn destino_cotacao(quote_id: &str) -> String {
    format!("#/planner?view=quotes&quoteId={}", codificar_uri(quote_id))
}

/// OData string literal: a single quote is doubled. The percent-encoding of the URL is the HTTP client's job.
fn literal_odata(texto: &str) -> String {
    format!("'{}'", texto.replace('\'', "''"))
}

/// `$filter` piece for `appnotification`, on the server: `$top` then counts only the titles of interest (a burst of "Serviço
/// editado" must not hide the urgent ones).
pub fn filtro_titulos() -> String {
    let mut partes: Vec<String> = TITULOS_APP_EXATOS.iter().map(|t| format!("title eq {}", literal_odata(t))).collect();
    partes.push(format!("startswith(title,{})", literal_odata(TITULO_APP_PREFIXO)));
    format!("({})", partes.join(" or "))
}

/// `$filter` piece for `cr40f_plannernotificacao`: only the types of interest.
pub fn filtro_tipos() -> String {
    let partes: Vec<String> = TIPOS_PLANNER.iter().map(|t| format!("cr40f_tipo eq {}", literal_odata(t))).collect();
    format!("({})", partes.join(" or "))
}

// ------------------------------------------------------------------ rows into notices

fn aviso_da_app(linha: &LinhaApp) -> Aviso {
    let titulo = linha.title.as_deref().unwrap_or("").trim().to_string();
    let corpo = linha.body.as_deref().unwrap_or("").trim().to_string();
    // Mention and new task belong to the Planner: they open the Planner even if the task's title cites an OS.
    let t = normalizar(&titulo);
    let planner = t.starts_with(&normalizar(TITULO_APP_PREFIXO)) || t == normalizar(TITULO_MENCAO);
    let destino = if planner { "#/planner".to_string() } else { destino_servico(numero_os(Some(&corpo)).as_deref()) };
    Aviso { id: linha.id.clone(), titulo, corpo, destino, createdon_ms: ms(&linha.createdon) }
}

fn aviso_do_planner(linha: &LinhaPlanner) -> Aviso {
    let tipo = linha.tipo.as_deref().unwrap_or("");
    let rotulo = if tipo == "quote_urgent" { "Cotação urgente" } else { "Pedido de conclusão" };
    let titulo = linha.titulo.as_deref().unwrap_or("").trim();
    let tarefa = linha.tarefa.as_deref().unwrap_or("");
    let cotacao = linha.cotacao.as_deref().unwrap_or("");
    let destino = if !tarefa.is_empty() {
        destino_tarefa(tarefa)
    } else if !cotacao.is_empty() {
        destino_cotacao(cotacao)
    } else if tipo == "quote_urgent" {
        "#/planner?view=quotes".to_string()
    } else {
        "#/planner".to_string()
    };
    Aviso {
        id: linha.id.clone(),
        titulo: rotulo.to_string(),
        corpo: if titulo.is_empty() { linha.mensagem.as_deref().unwrap_or("").trim().to_string() } else { titulo.to_string() },
        destino,
        createdon_ms: ms(&linha.createdon),
    }
}

/// Newer than the watermark (the watermark is the latest `createdon` already seen).
pub fn mais_novo_que(createdon_ms: i64, marca_ms: i64) -> bool {
    createdon_ms > marca_ms
}

/// The `appnotification` sometimes comes twice (same title and body, in the same second): the first stays. It holds across sources
/// too, and the same id twice is also one notice.
pub fn deduplicar(avisos: Vec<Aviso>) -> Vec<Aviso> {
    let mut vistos: HashSet<String> = HashSet::new();
    let mut saida = Vec::with_capacity(avisos.len());
    for aviso in avisos {
        let chave = format!("{}|{}|{}", normalizar(&aviso.titulo), aviso.corpo, aviso.createdon_ms.div_euclid(1_000));
        let chave_id = format!("id:{}", aviso.id);
        if vistos.contains(&chave) || vistos.contains(&chave_id) {
            continue;
        }
        vistos.insert(chave);
        vistos.insert(chave_id);
        saida.push(aviso);
    }
    saida
}

/// From the rows of both sources, the new notices (after the watermark), only of the types of interest, without repeats, oldest to
/// newest. A Planner row already read (`lidoem` filled) never warns.
pub fn avisos_novos(app: &[LinhaApp], planner: &[LinhaPlanner], marca_ms: i64) -> Vec<Aviso> {
    let da_app = app
        .iter()
        .filter(|l| titulo_de_interesse(l.title.as_deref()) && mais_novo_que(ms(&l.createdon), marca_ms))
        .map(aviso_da_app);
    let do_planner = planner
        .iter()
        .filter(|l| {
            tipo_planner_de_interesse(l.tipo.as_deref())
                && l.lidoem.as_deref().is_none_or(str::is_empty)
                && mais_novo_que(ms(&l.createdon), marca_ms)
        })
        .map(aviso_do_planner);
    let mut todos: Vec<Aviso> = da_app.chain(do_planner).collect();
    // Stable, like the Sistema's sort: ties keep the app-then-planner order.
    todos.sort_by_key(|a| a.createdon_ms);
    deduplicar(todos)
}

/// The greatest `createdon` between the current watermark and the rows seen (of any title): the next query starts after it.
pub fn proxima_marca(marca_ms: i64, criacoes_ms: &[i64]) -> i64 {
    criacoes_ms.iter().copied().fold(marca_ms, i64::max)
}

/// Where a query starts: the watermark minus the look-back.
pub fn inicio_consulta(marca_ms: i64) -> i64 {
    (marca_ms - FOLGA_CONSULTA_MS).max(0)
}

/// From the candidate notices, the ones that become a notification: never warned before (ids), not too old, and at most
/// `MAX_POR_CICLO` (the newest; the rest becomes one summary).
pub fn selecionar_avisos(candidatos: &[Aviso], avisados: &HashSet<String>, agora_ms: i64) -> Vec<Aviso> {
    let novos: Vec<&Aviso> = candidatos
        .iter()
        .filter(|a| !avisados.contains(&a.id) && agora_ms - a.createdon_ms <= IDADE_MAXIMA_MS)
        .collect();
    if novos.len() <= MAX_POR_CICLO {
        return novos.into_iter().cloned().collect();
    }
    let mostrados = &novos[novos.len() - (MAX_POR_CICLO - 1)..];
    let resto = novos.len() - mostrados.len();
    let resumo = Aviso {
        id: format!("resumo:{}", novos[novos.len() - 1].id),
        titulo: format!("Mais {resto} avisos"),
        corpo: "Veja as notificações no Sistema Betinhos.".to_string(),
        destino: "#/geral".to_string(),
        createdon_ms: novos[0].createdon_ms,
    };
    let mut saida = vec![resumo];
    saida.extend(mostrados.iter().map(|a| (*a).clone()));
    saida
}

// ------------------------------------------------------------------ state and cycle

/// What survives between cycles (and restarts): whose it is, one watermark per source, the ids already warned and whether the
/// "sign in again" toast went out. `None` watermark = first load of that source: the cycle only seeds it, the history does not become
/// notices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Estado {
    /// The Dataverse user (WhoAmI) the watermarks belong to.
    pub usuario: Option<String>,
    pub marca_app: Option<i64>,
    pub marca_planner: Option<i64>,
    /// Oldest first; at most `LIMITE_AVISADOS`.
    pub avisados: Vec<String>,
    /// The expired login was warned: a restart does not warn it again.
    pub login_avisado: bool,
}

const CABECALHO: &str = "betinhos-estado 2";

impl Estado {
    /// The state of `usuario`: this one when it is theirs, else a first load (another account signed in: its history is not ours
    /// to warn).
    pub fn do_usuario(&mut self, usuario: &str) {
        if self.usuario.as_deref() != Some(usuario) {
            *self = Estado { usuario: Some(usuario.to_string()), ..Estado::default() };
        }
    }

    /// First load of both sources: the cycle only seeds the watermarks and queries nothing.
    pub fn primeira_carga(&self) -> bool {
        self.marca_app.is_none() && self.marca_planner.is_none()
    }

    /// Where the `appnotification` query starts (`createdon gt …`); `None` while the source has no watermark (do not query it).
    pub fn inicio_app(&self) -> Option<i64> {
        self.marca_app.map(inicio_consulta)
    }

    /// Where the Planner query starts; `None` while the source has no watermark.
    pub fn inicio_planner(&self) -> Option<i64> {
        self.marca_planner.map(inicio_consulta)
    }

    /// The same state with the missing watermarks seeded at `agora + folga`: the query looks back by the same folga, so the first
    /// cycle starts at the instant of the load and does not warn what already existed.
    pub fn semeado(&self, agora_ms: i64) -> Estado {
        let semente = agora_ms + FOLGA_CONSULTA_MS;
        Estado { marca_app: self.marca_app.or(Some(semente)), marca_planner: self.marca_planner.or(Some(semente)), ..self.clone() }
    }

    /// Plain text, one `key=value` per line (no JSON dependency): header, `usuario=`, `app=`, `planner=` (each absent when unknown),
    /// `login_avisado=1` and one `avisado=` per id, oldest first. Ids with a line break cannot be written and are left out (a
    /// Dataverse GUID never has one).
    pub fn para_texto(&self) -> String {
        let mut saida = format!("{CABECALHO}\n");
        if let Some(u) = self.usuario.as_ref().filter(|u| !u.contains(['\n', '\r'])) {
            saida.push_str(&format!("usuario={u}\n"));
        }
        if let Some(m) = self.marca_app {
            saida.push_str(&format!("app={m}\n"));
        }
        if let Some(m) = self.marca_planner {
            saida.push_str(&format!("planner={m}\n"));
        }
        if self.login_avisado {
            saida.push_str("login_avisado=1\n");
        }
        let validos: Vec<&String> = self.avisados.iter().filter(|id| !id.contains(['\n', '\r'])).collect();
        for id in &validos[validos.len().saturating_sub(LIMITE_AVISADOS)..] {
            saida.push_str(&format!("avisado={id}\n"));
        }
        saida
    }

    /// The inverse of `para_texto`. A file that is not ours (or has another version) is `None`: the caller starts from a first load,
    /// which is safe (it warns nothing old). Unknown or broken lines are skipped.
    pub fn de_texto(texto: &str) -> Option<Estado> {
        let mut linhas = texto.lines();
        if linhas.next()?.trim_end() != CABECALHO {
            return None;
        }
        let mut estado = Estado::default();
        for linha in linhas {
            let Some((chave, valor)) = linha.split_once('=') else { continue };
            match chave {
                "usuario" if !valor.is_empty() => estado.usuario = Some(valor.to_string()),
                "login_avisado" => estado.login_avisado = valor.trim() == "1",
                "app" => estado.marca_app = valor.trim().parse().ok().or(estado.marca_app),
                "planner" => estado.marca_planner = valor.trim().parse().ok().or(estado.marca_planner),
                "avisado" if !valor.is_empty() => estado.avisados.push(valor.to_string()),
                _ => {}
            }
        }
        let excesso = estado.avisados.len().saturating_sub(LIMITE_AVISADOS);
        estado.avisados.drain(..excesso);
        Some(estado)
    }
}

/// One cycle without network, like `executarCiclo`. The caller queries each source from `Estado::inicio_app`/`inicio_planner` (a
/// source without watermark is not queried; pass `Ok(vec![])`) and hands the answers here:
/// - first load of both sources: only seeds the watermarks, no notice;
/// - a failed source (`Err`) counts as no rows and does NOT advance its watermark, so the next cycle asks again;
/// - the watermark advances (to the latest `createdon` seen) even with notifications off or the Sistema open: the caller decides
///   whether to show the notices, but the ids are already marked as warned, so closing the Sistema brings no old notices back;
/// - the candidates (after the look-back, of interest, de-duplicated) go to the warned ids; the notices are the ones selected from
///   them (not warned, not older than 15 min, at most 5 with a summary).
pub fn ciclo<E>(estado: &Estado, linhas_app: Result<Vec<LinhaApp>, E>, linhas_planner: Result<Vec<LinhaPlanner>, E>, agora_ms: i64) -> (Vec<Aviso>, Estado) {
    let semeado = estado.semeado(agora_ms);
    if estado.primeira_carga() {
        return (Vec::new(), semeado);
    }
    let app_ok = linhas_app.is_ok();
    let planner_ok = linhas_planner.is_ok();
    let linhas_app = linhas_app.unwrap_or_default();
    let linhas_planner = linhas_planner.unwrap_or_default();

    let mut candidatos: Vec<Aviso> = Vec::new();
    if let Some(inicio) = estado.inicio_app() {
        candidatos.extend(avisos_novos(&linhas_app, &[], inicio));
    }
    if let Some(inicio) = estado.inicio_planner() {
        candidatos.extend(avisos_novos(&[], &linhas_planner, inicio));
    }
    candidatos.sort_by_key(|a| a.createdon_ms);
    let candidatos = deduplicar(candidatos);

    let mut avisados = estado.avisados.clone();
    let ja_avisados: HashSet<String> = avisados.iter().cloned().collect();
    let avisos = selecionar_avisos(&candidatos, &ja_avisados, agora_ms);
    for c in &candidatos {
        if !ja_avisados.contains(&c.id) {
            avisados.push(c.id.clone());
        }
    }
    let excesso = avisados.len().saturating_sub(LIMITE_AVISADOS);
    avisados.drain(..excesso);

    let mut novo = Estado { avisados, ..semeado };
    if let (true, Some(marca)) = (app_ok, estado.marca_app) {
        let vistas: Vec<i64> = linhas_app.iter().map(|l| ms(&l.createdon)).collect();
        novo.marca_app = Some(proxima_marca(marca, &vistas));
    }
    if let (true, Some(marca)) = (planner_ok, estado.marca_planner) {
        let vistas: Vec<i64> = linhas_planner.iter().map(|l| ms(&l.createdon)).collect();
        novo.marca_planner = Some(proxima_marca(marca, &vistas));
    }
    (avisos, novo)
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> LinhaApp {
        LinhaApp {
            id: id.to_string(),
            title: Some("SERVIÇO EMERGENCIAL".into()),
            body: Some("Um novo serviço foi criado para HOJE 16:30.\nID: OS-14839".into()),
            createdon: "2026-12-11T16:00:00Z".into(),
        }
    }
    fn app_com(id: &str, title: &str, body: &str, createdon: &str) -> LinhaApp {
        LinhaApp { id: id.into(), title: Some(title.into()), body: Some(body.into()), createdon: createdon.into() }
    }
    fn plan(id: &str, tipo: &str) -> LinhaPlanner {
        LinhaPlanner {
            id: id.into(),
            tipo: Some(tipo.into()),
            titulo: Some("Cotação Embraer".into()),
            mensagem: None,
            lidoem: None,
            createdon: "2026-12-11T16:00:00Z".into(),
            tarefa: None,
            cotacao: None,
        }
    }
    fn marca() -> i64 {
        ms("2026-12-11T15:00:00Z")
    }
    fn ids(avisos: &[Aviso]) -> Vec<&str> {
        avisos.iter().map(|a| a.id.as_str()).collect()
    }

    // ---- time

    #[test]
    fn parse_iso_conhecido_e_ida_e_volta() {
        // `date -u -d 2026-12-11T19:30:05Z +%s` = 1797017405
        assert_eq!(parse_iso_ms("2026-12-11T19:30:05Z"), Some(1_797_017_405_000));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("2026-12-11T19:30:05.250Z"), Some(1_797_017_405_250));
        assert_eq!(parse_iso_ms("2026-12-11T19:30:05.5Z"), Some(1_797_017_405_500));
        assert_eq!(parse_iso_ms("2026-12-11T19:30:05.123456Z"), Some(1_797_017_405_123));
        assert_eq!(parse_iso_ms("2026-12-11T16:30:05-03:00"), Some(1_797_017_405_000));
        assert_eq!(parse_iso_ms("2026-12-11T19:30Z"), Some(1_797_017_400_000));
        assert_eq!(parse_iso_ms("2026-12-11"), Some(1_797_017_405_000 - (19 * 3600 + 30 * 60 + 5) * 1000));
        assert_eq!(parse_iso_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(iso_de_ms(1_797_017_405_250), "2026-12-11T19:30:05.250Z");
        assert_eq!(iso_de_ms(0), "1970-01-01T00:00:00.000Z");
        for t in [0, 951_782_400_000, 1_709_164_800_000, 1_797_017_405_999] {
            assert_eq!(parse_iso_ms(&iso_de_ms(t)), Some(t));
        }
    }

    #[test]
    fn parse_iso_invalido_vira_none_e_ms_zero() {
        for t in ["", "ontem", "2026-13-01T00:00:00Z", "2026-02-30T00:00:00Z", "2025-02-29", "2026-12-11T25:00:00Z", "2026-12-11T10:61:00Z", "2026-12-11T10:00:00X", "2026-12-11T10:00:00.Z"] {
            assert_eq!(parse_iso_ms(t), None, "{t}");
        }
        assert_eq!(ms("lixo"), 0);
    }

    // ---- filtro por título e tipo

    #[test]
    fn aceita_os_seis_titulos_e_ignora_o_resto() {
        for t in [
            "SERVIÇO EMERGENCIAL",
            "INCLUSÃO DO DIA POSTERIOR",
            "Serviço sem motorista designado",
            "Serviço não visualizado pelo motorista",
            "Você foi mencionado",
            "Nova tarefa: Ligar para X",
            "  serviço emergencial  ",
        ] {
            assert!(titulo_de_interesse(Some(t)), "{t}");
        }
        for t in ["Serviço editado", "Status alterado", ""] {
            assert!(!titulo_de_interesse(Some(t)), "{t}");
        }
        assert!(!titulo_de_interesse(None));
    }

    #[test]
    fn so_quote_urgent_e_completion_request_do_planner() {
        let mut lida = plan("e", "quote_urgent");
        lida.lidoem = Some("2026-12-11T16:01:00Z".into());
        let mut conclusao = plan("b", "completion_request");
        conclusao.titulo = Some("Fechar contrato".into());
        let avisos = avisos_novos(&[], &[plan("a", "quote_urgent"), conclusao, plan("c", "mention"), plan("d", "task_due_today"), lida], marca());
        assert_eq!(ids(&avisos), ["a", "b"]);
        assert_eq!((avisos[0].titulo.as_str(), avisos[0].corpo.as_str()), ("Cotação urgente", "Cotação Embraer"));
        assert_eq!((avisos[1].titulo.as_str(), avisos[1].corpo.as_str()), ("Pedido de conclusão", "Fechar contrato"));
    }

    #[test]
    fn lidoem_vazio_conta_como_nao_lido_e_mensagem_cobre_titulo_vazio() {
        let mut l = plan("a", "quote_urgent");
        l.lidoem = Some(String::new());
        l.titulo = Some("   ".into());
        l.mensagem = Some("  Mensagem  ".into());
        let avisos = avisos_novos(&[], &[l], marca());
        assert_eq!(avisos[0].corpo, "Mensagem");
    }

    // ---- marca d'água

    #[test]
    fn so_avisa_o_que_e_mais_novo_que_a_marca() {
        let velha = app_com("velha", "SERVIÇO EMERGENCIAL", "ID: OS-2", "2026-12-11T14:00:00Z");
        let mut nova = app("nova");
        nova.body = Some("ID: OS-1".into());
        assert_eq!(ids(&avisos_novos(&[velha, nova], &[], marca())), ["nova"]);
    }

    #[test]
    fn a_proxima_marca_e_o_maior_createdon_visto() {
        assert_eq!(proxima_marca(marca(), &[ms("2026-12-11T16:00:00Z"), ms("2026-12-11T15:30:00Z")]), ms("2026-12-11T16:00:00Z"));
        assert_eq!(proxima_marca(marca(), &[]), marca());
    }

    #[test]
    fn inicio_da_consulta_volta_a_folga_e_nao_fica_negativo() {
        assert_eq!(inicio_consulta(marca()), marca() - 120_000);
        assert_eq!(inicio_consulta(1_000), 0);
    }

    // ---- deduplicação

    #[test]
    fn mesmo_titulo_e_corpo_no_mesmo_segundo_vira_um_aviso() {
        let a = app_com("1", "Você foi mencionado", "Menção em comentário. Tarefa: X", "2026-12-11T16:00:00.100Z");
        let b = app_com("2", "Você foi mencionado", "Menção em comentário. Tarefa: X", "2026-12-11T16:00:00.800Z");
        assert_eq!(ids(&avisos_novos(&[a, b], &[], marca())), ["1"]);
    }

    #[test]
    fn segundos_ou_corpos_diferentes_continuam_separados() {
        let base = Aviso { id: String::new(), titulo: "T".into(), corpo: "c".into(), destino: "#/x".into(), createdon_ms: ms("2026-12-11T16:00:00Z") };
        let a = Aviso { id: "1".into(), ..base.clone() };
        let b = Aviso { id: "2".into(), createdon_ms: ms("2026-12-11T16:00:05Z"), ..base.clone() };
        let c = Aviso { id: "3".into(), corpo: "d".into(), ..base };
        assert_eq!(deduplicar(vec![a, b, c]).len(), 3);
    }

    #[test]
    fn o_mesmo_id_duas_vezes_e_um_aviso_so() {
        let a = Aviso { id: "1".into(), titulo: "T".into(), corpo: "c".into(), destino: "#/x".into(), createdon_ms: 5_000 };
        let b = Aviso { corpo: "outro".into(), createdon_ms: 9_000, ..a.clone() };
        assert_eq!(deduplicar(vec![a, b]).len(), 1);
    }

    // ---- destino do clique

    #[test]
    fn a_os_do_corpo_leva_a_lista_geral_filtrada_por_ela() {
        assert_eq!(numero_os(Some("Um novo serviço foi criado.\nID: OS-14839")).as_deref(), Some("OS-14839"));
        assert_eq!(numero_os(Some("O serviço OS-14483 (Embraer) está sem motorista")).as_deref(), Some("OS-14483"));
        assert_eq!(numero_os(Some("sem número")), None);
        assert_eq!(numero_os(None), None);
        let avisos = avisos_novos(&[app("1")], &[], marca());
        assert_eq!(avisos[0].destino, "#/geral?q=OS-14839");
    }

    #[test]
    fn numero_os_respeita_o_limite_de_palavra_e_ignora_caixa() {
        assert_eq!(numero_os(Some("ver os-77.")).as_deref(), Some("OS-77"));
        assert_eq!(numero_os(Some("BOS-12")), None);
        assert_eq!(numero_os(Some("OS-12a")), None);
        assert_eq!(numero_os(Some("OS-")), None);
        assert_eq!(numero_os(Some("BOS-1 e OS-2")).as_deref(), Some("OS-2"));
        assert_eq!(numero_os(Some("ação OS-5")).as_deref(), Some("OS-5"));
        assert_eq!(numero_os(Some("çOS-5")).as_deref(), Some("OS-5"));
    }

    #[test]
    fn destinos_codificam_como_encode_uri_component() {
        assert_eq!(destino_servico(Some("OS-1")), "#/geral?q=OS-1");
        assert_eq!(destino_servico(None), "#/geral");
        assert_eq!(destino_tarefa("a b&c/é"), "#/planner?view=board&taskId=a%20b%26c%2F%C3%A9");
        assert_eq!(destino_cotacao("Q-9"), "#/planner?view=quotes&quoteId=Q-9");
    }

    #[test]
    fn mencao_e_tarefa_nova_abrem_o_planner_e_planner_leva_ao_registro() {
        let mencao = app_com("1", "Você foi mencionado", "Menção em comentário. Tarefa: X", "2026-12-11T16:00:00Z");
        let tarefa_com_os = app_com("2", "Nova tarefa: conferir OS-123", "Tarefa sobre a OS-123", "2026-12-11T16:00:00Z");
        let avisos = avisos_novos(&[mencao, tarefa_com_os], &[], marca());
        assert_eq!(avisos[0].destino, "#/planner");
        assert_eq!(avisos[1].destino, "#/planner");

        let mut p1 = plan("p1", "completion_request");
        p1.tarefa = Some("T-1".into());
        let mut p2 = plan("p2", "quote_urgent");
        p2.createdon = "2026-12-11T16:05:00Z".into();
        p2.cotacao = Some("Q-9".into());
        let mut p3 = plan("p3", "quote_urgent");
        p3.createdon = "2026-12-11T16:06:00Z".into();
        let mut p4 = plan("p4", "completion_request");
        p4.createdon = "2026-12-11T16:07:00Z".into();
        let avisos = avisos_novos(&[], &[p1, p2, p3, p4], marca());
        assert_eq!(avisos[0].destino, "#/planner?view=board&taskId=T-1");
        assert_eq!(avisos[1].destino, "#/planner?view=quotes&quoteId=Q-9");
        assert_eq!(avisos[2].destino, "#/planner?view=quotes");
        assert_eq!(avisos[3].destino, "#/planner");
    }

    #[test]
    fn avisos_vem_do_mais_antigo_para_o_mais_novo_entre_as_fontes() {
        let mut p = plan("p", "quote_urgent");
        p.createdon = "2026-12-11T15:30:00Z".into();
        let avisos = avisos_novos(&[app("a")], &[p], marca());
        assert_eq!(ids(&avisos), ["p", "a"]);
    }

    // ---- filtros OData

    #[test]
    fn filtros_odata_com_aspas_escapadas() {
        assert_eq!(
            filtro_titulos(),
            "(title eq 'SERVIÇO EMERGENCIAL' or title eq 'INCLUSÃO DO DIA POSTERIOR' or title eq 'Serviço sem motorista designado' \
             or title eq 'Serviço não visualizado pelo motorista' or title eq 'Você foi mencionado' or startswith(title,'Nova tarefa:'))"
        );
        assert_eq!(filtro_tipos(), "(cr40f_tipo eq 'quote_urgent' or cr40f_tipo eq 'completion_request')");
        assert_eq!(literal_odata("O'Brien"), "'O''Brien'");
    }

    // ---- seleção

    fn aviso_em(id: &str, createdon_ms: i64) -> Aviso {
        Aviso { id: id.into(), titulo: format!("T{id}"), corpo: id.into(), destino: "#/geral".into(), createdon_ms }
    }

    #[test]
    fn descarta_o_avisado_e_o_velho_demais() {
        let agora = 10_000_000;
        let candidatos = [aviso_em("velho", agora - IDADE_MAXIMA_MS - 1), aviso_em("limite", agora - IDADE_MAXIMA_MS), aviso_em("feito", agora - 1_000), aviso_em("novo", agora - 2_000)];
        let avisados: HashSet<String> = ["feito".to_string()].into();
        assert_eq!(ids(&selecionar_avisos(&candidatos, &avisados, agora)), ["limite", "novo"]);
    }

    #[test]
    fn ate_cinco_passam_inteiros_e_seis_viram_resumo_mais_quatro() {
        let agora = 10_000_000;
        let cinco: Vec<Aviso> = (1..=5).map(|i| aviso_em(&i.to_string(), agora - 100 + i)).collect();
        assert_eq!(selecionar_avisos(&cinco, &HashSet::new(), agora).len(), 5);

        let seis: Vec<Aviso> = (1..=6).map(|i| aviso_em(&i.to_string(), agora - 100 + i)).collect();
        let sel = selecionar_avisos(&seis, &HashSet::new(), agora);
        assert_eq!(ids(&sel), ["resumo:6", "3", "4", "5", "6"]);
        assert_eq!(sel[0].titulo, "Mais 2 avisos");
        assert_eq!(sel[0].corpo, "Veja as notificações no Sistema Betinhos.");
        assert_eq!(sel[0].destino, "#/geral");
        assert_eq!(sel[0].createdon_ms, seis[0].createdon_ms);
    }

    // ---- estado

    #[test]
    fn estado_vai_e_volta_em_texto() {
        let e = Estado { marca_app: Some(1_797_017_405_000), avisados: vec!["a".into(), "b-2".into()], ..Estado::default() };
        assert_eq!(Estado::de_texto(&e.para_texto()), Some(e));
        let com_tudo = Estado { usuario: Some("6f9619ff-8b86-d011-b42d-00c04fc964ff".into()), login_avisado: true, ..estado_com(7) };
        assert_eq!(Estado::de_texto(&com_tudo.para_texto()), Some(com_tudo));
        let cheio = Estado { marca_app: Some(1), marca_planner: Some(2), avisados: (0..250).map(|i| format!("id{i}")).collect(), ..Estado::default() };
        let lido = Estado::de_texto(&cheio.para_texto()).unwrap();
        assert_eq!(lido.avisados.len(), LIMITE_AVISADOS);
        assert_eq!(lido.avisados.first().map(String::as_str), Some("id50"));
        assert_eq!(lido.avisados.last().map(String::as_str), Some("id249"));
    }

    #[test]
    fn texto_que_nao_e_nosso_nao_vira_estado() {
        assert_eq!(Estado::de_texto(""), None);
        assert_eq!(Estado::de_texto("{\"x\":1}"), None);
        assert_eq!(Estado::de_texto("betinhos-estado 9\napp=1\n"), None);
        assert_eq!(Estado::de_texto("betinhos-estado 1\napp=1\n"), None, "the version without the user is a first load");
        let e = Estado::de_texto("betinhos-estado 2\napp=abc\nlixo\nplanner=7\nfuturo=1\n").unwrap();
        assert_eq!((e.marca_app, e.marca_planner), (None, Some(7)));
    }

    #[test]
    fn outro_usuario_e_primeira_carga() {
        let mut e = Estado { usuario: Some("u1".into()), login_avisado: true, avisados: vec!["a".into()], ..estado_com(7) };
        let antes = e.clone();
        e.do_usuario("u1");
        assert_eq!(e, antes, "same user: nothing changes");
        e.do_usuario("u2");
        assert_eq!(e, Estado { usuario: Some("u2".into()), ..Estado::default() });
        assert!(e.primeira_carga());
    }

    #[test]
    fn debug_nao_imprime_texto() {
        let a = Aviso { id: "abc".into(), titulo: "segredo".into(), corpo: "OS-999 confidencial".into(), destino: "#/geral".into(), createdon_ms: 0 };
        let s = format!("{a:?}");
        assert!(s.contains("abc") && !s.contains("segredo") && !s.contains("OS-999"), "{s}");
        let l = format!("{:?}", app_com("x", "segredo", "OS-999", "2026-12-11T16:00:00Z"));
        assert!(!l.contains("segredo") && !l.contains("OS-999"), "{l}");
        let p = format!("{:?}", plan("y", "quote_urgent"));
        assert!(!p.contains("Embraer"), "{p}");
    }

    // ---- ciclo

    type Erro = &'static str;
    const AGORA: i64 = 1_797_017_405_000; // 2026-12-11T19:30:05Z

    fn estado_com(marca_ms: i64) -> Estado {
        Estado { marca_app: Some(marca_ms), marca_planner: Some(marca_ms), ..Estado::default() }
    }
    fn linha_app_agora(id: &str, atras_ms: i64) -> LinhaApp {
        LinhaApp { createdon: iso_de_ms(AGORA - atras_ms), ..app(id) }
    }

    #[test]
    fn primeira_carga_nao_avisa_o_historico_e_semeia_a_frente() {
        let historico = || -> Vec<LinhaApp> { (0..10).map(|i| linha_app_agora(&format!("h{i}"), 60_000 * (i + 1))).collect() };
        let (avisos, novo) = ciclo::<Erro>(&Estado::default(), Ok(historico()), Ok(vec![]), AGORA);
        assert!(avisos.is_empty());
        assert_eq!(novo.marca_app, Some(AGORA + FOLGA_CONSULTA_MS));
        assert_eq!(novo.marca_planner, Some(AGORA + FOLGA_CONSULTA_MS));
        assert!(novo.avisados.is_empty());
        // O primeiro ciclo de verdade começa no instante da carga: o histórico (antes de AGORA) continua de fora.
        assert_eq!(novo.inicio_app(), Some(AGORA));
        let (avisos, _) = ciclo::<Erro>(&novo, Ok(historico()), Ok(vec![]), AGORA + 60_000);
        assert!(avisos.is_empty());
    }

    #[test]
    fn uma_fonte_sem_marca_so_semeia_e_a_outra_segue() {
        let estado = Estado { marca_app: Some(AGORA - 600_000), ..Estado::default() };
        let (avisos, novo) = ciclo::<Erro>(&estado, Ok(vec![linha_app_agora("a", 10_000)]), Ok(vec![plan("p", "quote_urgent")]), AGORA);
        assert_eq!(ids(&avisos), ["a"]);
        assert_eq!(novo.marca_planner, Some(AGORA + FOLGA_CONSULTA_MS));
        assert_eq!(novo.marca_app, Some(AGORA - 10_000));
    }

    #[test]
    fn avisa_o_novo_e_avanca_a_marca_ate_o_maior_createdon_visto() {
        let estado = estado_com(AGORA - 600_000);
        let ignorada = LinhaApp { title: Some("Serviço editado".into()), createdon: iso_de_ms(AGORA - 1_000), ..app("x") };
        let (avisos, novo) = ciclo::<Erro>(&estado, Ok(vec![linha_app_agora("a", 30_000), ignorada]), Ok(vec![]), AGORA);
        assert_eq!(ids(&avisos), ["a"]);
        // A linha de qualquer título faz a marca avançar; sem linhas do Planner ela fica onde estava.
        assert_eq!(novo.marca_app, Some(AGORA - 1_000));
        assert_eq!(novo.marca_planner, Some(AGORA - 600_000));
        assert_eq!(novo.avisados, ["a"]);
    }

    #[test]
    fn fonte_com_erro_nao_avanca_a_marca_e_a_outra_avanca() {
        let estado = estado_com(AGORA - 600_000);
        let mut recente = plan("q", "quote_urgent");
        recente.createdon = iso_de_ms(AGORA - 5_000);
        let (avisos, novo) = ciclo::<Erro>(&estado, Err("500"), Ok(vec![recente]), AGORA);
        assert_eq!(ids(&avisos), ["q"]);
        assert_eq!(novo.marca_app, estado.marca_app, "a fonte que falhou não avança");
        assert_eq!(novo.marca_planner, Some(AGORA - 5_000));
        let (avisos, novo) = ciclo::<Erro>(&estado, Err("a"), Err("b"), AGORA);
        assert!(avisos.is_empty());
        assert_eq!(novo, estado);
    }

    #[test]
    fn aviso_ja_avisado_nao_repete_com_a_folga_de_dois_minutos() {
        let estado = estado_com(AGORA - 600_000);
        let linha = linha_app_agora("a", 30_000);
        let (avisos, depois) = ciclo::<Erro>(&estado, Ok(vec![linha.clone()]), Ok(vec![]), AGORA);
        assert_eq!(ids(&avisos), ["a"]);
        // Um minuto depois a consulta volta 2 min antes da marca e traz a mesma linha de novo.
        assert!(depois.inicio_app().unwrap() < AGORA - 30_000);
        let (avisos, depois2) = ciclo::<Erro>(&depois, Ok(vec![linha]), Ok(vec![]), AGORA + 60_000);
        assert!(avisos.is_empty());
        assert_eq!(depois2.avisados, ["a"]);
    }

    #[test]
    fn seis_novos_viram_resumo_e_quatro_e_todos_ficam_avisados() {
        let estado = estado_com(AGORA - 600_000);
        let linhas: Vec<LinhaApp> = (1..=6).map(|i| LinhaApp { body: Some(format!("ID: OS-{i}")), ..linha_app_agora(&format!("n{i}"), 70_000 - i * 1_000) }).collect();
        let (avisos, novo) = ciclo::<Erro>(&estado, Ok(linhas), Ok(vec![]), AGORA);
        assert_eq!(ids(&avisos), ["resumo:n6", "n3", "n4", "n5", "n6"]);
        assert_eq!(avisos[0].titulo, "Mais 2 avisos");
        assert_eq!(novo.avisados.len(), 6);
    }

    #[test]
    fn aviso_com_mais_de_quinze_minutos_nao_aparece_mas_conta_como_visto() {
        // O PC acordou da suspensão: a marca é de 40 min atrás e a linha, de 20 min.
        let estado = estado_com(AGORA - 2_400_000);
        let (avisos, novo) = ciclo::<Erro>(&estado, Ok(vec![linha_app_agora("velha", 1_200_000)]), Ok(vec![]), AGORA);
        assert!(avisos.is_empty());
        assert_eq!(novo.avisados, ["velha"]);
        assert_eq!(novo.marca_app, Some(AGORA - 1_200_000));
    }

    #[test]
    fn duplicata_da_appnotification_vira_um_aviso_no_ciclo() {
        let estado = estado_com(AGORA - 600_000);
        let a = LinhaApp { createdon: iso_de_ms(AGORA - 20_000), ..app("1") };
        let b = LinhaApp { createdon: iso_de_ms(AGORA - 20_000 + 300), ..app("2") };
        let (avisos, _) = ciclo::<Erro>(&estado, Ok(vec![a, b]), Ok(vec![]), AGORA);
        assert_eq!(avisos.len(), 1);
    }

    #[test]
    fn os_avisados_guardam_so_os_duzentos_mais_recentes() {
        let mut estado = estado_com(AGORA - 600_000);
        estado.avisados = (0..200).map(|i| format!("velho{i}")).collect();
        let (_, novo) = ciclo::<Erro>(&estado, Ok(vec![linha_app_agora("novo", 1_000)]), Ok(vec![]), AGORA);
        assert_eq!(novo.avisados.len(), LIMITE_AVISADOS);
        assert_eq!(novo.avisados.first().map(String::as_str), Some("velho1"));
        assert_eq!(novo.avisados.last().map(String::as_str), Some("novo"));
    }
}
