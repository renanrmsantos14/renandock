//! Cliente só-leitura da Web API do Dataverse (`<org>/api/data/v9.2/`).
//!
//! Regra dura: este cliente SÓ faz GET. Não existe (e não deve existir) método que escreva no Dataverse; a feature "categoria
//! Betinhos" nem marca aviso como lido. O corpo das respostas nunca vai para o log.

use std::sync::Arc;

use super::auth::{Erro, Sessao, agente, classificar_ureq, codificar_mantendo};

const API: &str = "/api/data/v9.2/";

/// Cliente do Dataverse de uma sessão. Barato de clonar; pode ir para a thread do ciclo.
#[derive(Clone)]
pub struct Cliente {
    sessao: Arc<Sessao>,
    agente: ureq::Agent,
}

impl std::fmt::Debug for Cliente {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cliente").field("ambiente", &self.sessao.ambiente()).finish()
    }
}

impl Cliente {
    pub fn new(sessao: Arc<Sessao>) -> Cliente {
        Cliente { sessao, agente: agente() }
    }

    pub fn sessao(&self) -> &Arc<Sessao> {
        &self.sessao
    }

    /// GET em `<org>/api/data/v9.2/<caminho_com_query>`. A query vai crua (`$filter=a eq 1 and b eq 'x'`); o percent-encode é
    /// feito aqui. Um 401 renova o token uma vez e repete.
    pub fn get_json(&self, caminho_com_query: &str) -> Result<serde_json::Value, Erro> {
        let url = montar_url(self.sessao.ambiente().url(), caminho_com_query);
        let token = self.sessao.token()?;
        match self.get(&url, &token)? {
            Resposta::Ok(v) => Ok(v),
            Resposta::NaoAutorizado => {
                let token = self.sessao.renovar()?;
                match self.get(&url, &token)? {
                    Resposta::Ok(v) => Ok(v),
                    Resposta::NaoAutorizado => Err(Erro::LoginExpirado),
                }
            }
        }
    }

    /// Id do usuário logado (`WhoAmI`), sem chaves e em minúsculas.
    pub fn who_am_i(&self) -> Result<String, Erro> {
        ler_who_am_i(&self.get_json("WhoAmI")?)
    }

    /// Id do funcionário ativo ligado ao usuário do Dataverse (`cr40f_funcionarioses`), ou `None` se não houver.
    pub fn funcionario(&self, user_id: &str) -> Result<Option<String>, Erro> {
        let id = limpar_id(user_id).ok_or_else(|| Erro::Resposta("id de usuário inválido".into()))?;
        let v = self.get_json(&format!(
            "cr40f_funcionarioses?$select=cr40f_funcionariosid&$filter=_cr40f_usuariodataverse_value eq {id} and statecode eq 0&$top=1"
        ))?;
        ler_funcionario(&v)
    }

    fn get(&self, url: &str, token: &str) -> Result<Resposta, Erro> {
        let mut r = self
            .agente
            .get(url)
            .header("Authorization", format!("Bearer {token}"))
            .header("OData-Version", "4.0")
            .header("OData-MaxVersion", "4.0")
            .header("Accept", "application/json")
            .call()
            .map_err(|e| classificar_ureq(&e))?;
        let status = r.status().as_u16();
        if status == 401 {
            return Ok(Resposta::NaoAutorizado);
        }
        classificar_status(status)?;
        let corpo = r.body_mut().read_to_string().map_err(|e| classificar_ureq(&e))?;
        serde_json::from_str(&corpo).map(Resposta::Ok).map_err(|_| Erro::Resposta("JSON inválido".into()))
    }
}

enum Resposta {
    Ok(serde_json::Value),
    NaoAutorizado,
}

/// Status HTTP de uma resposta do Dataverse: 2xx segue; 401 (depois da nova tentativa) é login expirado; o resto é `Http`.
pub(crate) fn classificar_status(status: u16) -> Result<(), Erro> {
    match status {
        200..=299 => Ok(()),
        401 => Err(Erro::LoginExpirado),
        s => Err(Erro::Http(s)),
    }
}

/// `<org>/api/data/v9.2/<caminho>?<query>`, com o caminho e cada nome e valor da query codificados. A query é dividida em `&`
/// (os valores não podem ter `&` cru; nenhuma consulta da feature tem) e cada par no primeiro `=`.
pub(crate) fn montar_url(org: &str, caminho_com_query: &str) -> String {
    let (caminho, query) = match caminho_com_query.split_once('?') {
        Some((c, q)) => (c, Some(q)),
        None => (caminho_com_query, None),
    };
    let mut url = String::with_capacity(org.len() + API.len() + caminho_com_query.len() * 2);
    url.push_str(org.trim_end_matches('/'));
    url.push_str(API);
    // no caminho ficam os separadores de segmento e da chave: `contacts(guid)`, `cr40f_x(cr40f_codigo='A')`
    url.push_str(&codificar_mantendo(caminho.trim_start_matches('/'), b"/()',=@$:"));
    if let Some(query) = query.filter(|q| !q.is_empty()) {
        url.push('?');
        for (i, par) in query.split('&').enumerate() {
            if i > 0 {
                url.push('&');
            }
            match par.split_once('=') {
                Some((k, v)) => {
                    url.push_str(&codificar_mantendo(k, b"$@"));
                    url.push('=');
                    url.push_str(&codificar_mantendo(v, b""));
                }
                None => url.push_str(&codificar_mantendo(par, b"$@")),
            }
        }
    }
    url
}

/// Id de GUID sem chaves, em minúsculas; `None` se não parecer um GUID (protege a consulta montada com ele).
pub(crate) fn limpar_id(id: &str) -> Option<String> {
    let s = id.trim().trim_start_matches('{').trim_end_matches('}').to_ascii_lowercase();
    let ok = s.len() == 36
        && s.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
    ok.then_some(s)
}

pub(crate) fn ler_who_am_i(v: &serde_json::Value) -> Result<String, Erro> {
    v.get("UserId").and_then(|u| u.as_str()).and_then(limpar_id).ok_or_else(|| Erro::Resposta("WhoAmI sem UserId".into()))
}

pub(crate) fn ler_funcionario(v: &serde_json::Value) -> Result<Option<String>, Erro> {
    let linhas = v.get("value").and_then(|l| l.as_array()).ok_or_else(|| Erro::Resposta("funcionário: sem value".into()))?;
    Ok(linhas.first().and_then(|l| l.get("cr40f_funcionariosid")).and_then(|id| id.as_str()).and_then(limpar_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ORG: &str = "https://org23b93544.crm2.dynamics.com";

    #[test]
    fn url_sem_query() {
        assert_eq!(montar_url(ORG, "WhoAmI"), "https://org23b93544.crm2.dynamics.com/api/data/v9.2/WhoAmI");
        assert_eq!(montar_url(&format!("{ORG}/"), "/WhoAmI?"), "https://org23b93544.crm2.dynamics.com/api/data/v9.2/WhoAmI");
    }

    #[test]
    fn url_com_query_codificada() {
        let url = montar_url(
            ORG,
            "appnotifications?$select=title,createdon&$filter=_ownerid_value eq 1a2b and (title eq 'SERVIÇO EMERGENCIAL' or startswith(title,'Nova tarefa:')) and createdon gt 2026-12-12T20:00:00Z&$orderby=createdon desc&$top=50",
        );
        assert_eq!(
            url,
            "https://org23b93544.crm2.dynamics.com/api/data/v9.2/appnotifications\
             ?$select=title%2Ccreatedon\
             &$filter=_ownerid_value%20eq%201a2b%20and%20%28title%20eq%20%27SERVI%C3%87O%20EMERGENCIAL%27%20or%20startswith%28title%2C%27Nova%20tarefa%3A%27%29%29%20and%20createdon%20gt%202026-12-12T20%3A00%3A00Z\
             &$orderby=createdon%20desc\
             &$top=50"
        );
        assert!(!url.contains(' '));
    }

    #[test]
    fn url_com_chave_no_caminho() {
        assert_eq!(
            montar_url(ORG, "systemusers(00000000-0000-0000-0000-000000000001)?$select=fullname"),
            "https://org23b93544.crm2.dynamics.com/api/data/v9.2/systemusers(00000000-0000-0000-0000-000000000001)?$select=fullname"
        );
    }

    #[test]
    fn status_classificado() {
        assert_eq!(classificar_status(200), Ok(()));
        assert_eq!(classificar_status(204), Ok(()));
        assert_eq!(classificar_status(401), Err(Erro::LoginExpirado));
        assert_eq!(classificar_status(403), Err(Erro::Http(403)));
        assert_eq!(classificar_status(429), Err(Erro::Http(429)));
        assert_eq!(classificar_status(503), Err(Erro::Http(503)));
    }

    #[test]
    fn ids() {
        assert_eq!(limpar_id("{6F9619FF-8B86-D011-B42D-00C04FC964FF}").as_deref(), Some("6f9619ff-8b86-d011-b42d-00c04fc964ff"));
        assert_eq!(limpar_id("6f9619ff-8b86-d011-b42d-00c04fc964ff").as_deref(), Some("6f9619ff-8b86-d011-b42d-00c04fc964ff"));
        assert_eq!(limpar_id("6f9619ff-8b86-d011-b42d-00c04fc964f"), None);
        assert_eq!(limpar_id("6f9619ff 8b86-d011-b42d-00c04fc964ff"), None);
        assert_eq!(limpar_id("x' or 1 eq 1 or 'a"), None);
    }

    #[test]
    fn who_am_i() {
        let v = json!({"@odata.context":"x","BusinessUnitId":"b","UserId":"6F9619FF-8B86-D011-B42D-00C04FC964FF","OrganizationId":"o"});
        assert_eq!(ler_who_am_i(&v).as_deref(), Ok("6f9619ff-8b86-d011-b42d-00c04fc964ff"));
        assert!(matches!(ler_who_am_i(&json!({})), Err(Erro::Resposta(_))));
    }

    #[test]
    fn funcionario() {
        let v = json!({"value":[{"cr40f_funcionariosid":"6f9619ff-8b86-d011-b42d-00c04fc964ff"}]});
        assert_eq!(ler_funcionario(&v), Ok(Some("6f9619ff-8b86-d011-b42d-00c04fc964ff".into())));
        assert_eq!(ler_funcionario(&json!({"value":[]})), Ok(None));
        assert!(matches!(ler_funcionario(&json!({"erro":1})), Err(Erro::Resposta(_))));
    }
}
