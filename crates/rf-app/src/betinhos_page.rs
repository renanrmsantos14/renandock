//! Settings -> Betinhos: the environment of the Sistema Betinhos notices (PROD, the default, or DEV), the Microsoft sign-in and what
//! the notice cycle is doing now (`betinhos::ciclo`). The page only shows and asks: the cycle, the login and the token live in
//! `betinhos/`. What the page decides on its own (the line of text of each [`Situacao`], which button it gets, which environment a
//! stored word means) is plain functions, tested without a window.
//!
//! The page redraws once a second while it is on screen (the state changes in the background: the login ends in the browser, the
//! cycle answers): [`seen`] is called by every drawing of the page and keeps one light timer alive for as long as it is called.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as L;
use gpui_kit::*;

use crate::betinhos::auth::{Ambiente, Sessao};
use crate::betinhos::ciclo::{self, Situacao};
use crate::select_box::{Choice, select_box};
use crate::settings::{self, Settings};
use crate::settings_view::{button, card};
use crate::t;
use crate::theme::Palette;

/// Which button the state line gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Acao {
    Entrar,
    Sair,
}

/// The environment the setting names: "dev" is DEV, anything else (and the default) is PROD, the read-only one.
pub(crate) fn ambiente_de(s: &Settings) -> Ambiente {
    if s.betinhos_ambiente.eq_ignore_ascii_case(Ambiente::Dev.chave()) { Ambiente::Dev } else { Ambiente::Prod }
}

/// The words of the state line.
pub(crate) fn texto(situacao: &Situacao) -> String {
    match situacao {
        Situacao::Desligado => t!("Devre dışı").to_string(),
        Situacao::Entrando => t!("Giriş yapılıyor… (tarayıcıda tamamlayın)").to_string(),
        Situacao::Conectado { ambiente } => t!("Bağlı · {ambiente}").replace("{ambiente}", ambiente.rotulo()),
        Situacao::LoginExpirado => t!("Oturum süresi doldu").to_string(),
        Situacao::SemRede => t!("Ağ yok · yeniden denenecek").to_string(),
        Situacao::Erro(msg) => t!("Hata: {msg}").replace("{msg}", msg),
    }
}

/// The button of a state: sign in where there is no working login, sign out where there is one, none while the browser is open.
pub(crate) fn acao(situacao: &Situacao) -> Option<Acao> {
    match situacao {
        Situacao::Desligado | Situacao::LoginExpirado | Situacao::Erro(_) => Some(Acao::Entrar),
        Situacao::Conectado { .. } | Situacao::SemRede => Some(Acao::Sair),
        Situacao::Entrando => None,
    }
}

/// Picks an environment: the cycle of the other one stops (its login stays in its file) and the picked one starts at once when it
/// has a saved login; without one the page offers "Giriş yap".
fn trocar(novo: Ambiente, cx: &mut App) {
    if ambiente_de(cx.global::<Settings>()) == novo {
        return;
    }
    settings::update(cx, |s| s.betinhos_ambiente = novo.chave().to_string());
    ciclo::desligar();
    ciclo::ligar(novo);
    cx.refresh_windows();
}

/// Called at startup (main process): the cycle of the chosen environment, from its saved login.
pub(crate) fn iniciar(cx: &mut App) {
    ciclo::ligar(ambiente_de(cx.global::<Settings>()));
}

pub(crate) fn page(p: &Palette, s: &Settings, _cx: &mut App) -> Vec<AnyElement> {
    let atual = ambiente_de(s);
    let situacao = ciclo::situacao();
    let ajuda = div().pb_1().text_sm().text_color(p.text_secondary).child(t!("Sistema Betinhos'un uyarılarını, Sistem kapalıyken bile zilde gösterir."));
    let ambiente = card(
        p,
        L::Globe,
        t!("Ortam"),
        Some(t!("PROD gerçek veridir (yalnız okunur); DEV deneme içindir.")),
        select_box("betinhos-ambiente", p, atual.rotulo(), move |_| {
            [Ambiente::Prod, Ambiente::Dev].into_iter().map(|a| Choice::new(a.rotulo(), a == atual, move |_, cx| trocar(a, cx))).collect()
        }),
    );
    let controle = match acao(&situacao) {
        Some(Acao::Entrar) => button("betinhos-entrar", p, t!("Giriş yap"), move |_, cx| {
            ciclo::entrar(ambiente_de(cx.global::<Settings>()));
            cx.refresh_windows();
        }),
        Some(Acao::Sair) => {
            // (the one that is connected, which is the chosen one unless the setting was edited by hand meanwhile)
            let alvo = if let Situacao::Conectado { ambiente } = &situacao { *ambiente } else { atual };
            button("betinhos-sair", p, t!("Çıkış yap"), move |_, cx| {
                ciclo::desligar();
                Sessao::sair(alvo);
                cx.refresh_windows();
            })
        }
        None => div().into_any_element(),
    };
    let estado = card(p, L::User, t!("Durum"), Some(texto(&situacao).as_str()), controle);
    vec![ajuda.into_any_element(), ambiente, estado]
}

static VISTA: Mutex<Option<Instant>> = Mutex::new(None);
static ATIVO: AtomicBool = AtomicBool::new(false);
/// The page counts as left when it has not been drawn for this long (the timer redraws it every second while it is on screen).
const SUMIU: Duration = Duration::from_millis(2500);

/// The page was drawn in `window`: keeps the one-second redraw alive. It ends by itself when the page is no longer drawn (another
/// page, a search, the window closed or minimized), and the next drawing of the page starts it again.
pub(crate) fn seen(window: AnyWindowHandle, cx: &mut App) {
    *VISTA.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    if ATIVO.swap(true, Ordering::Relaxed) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let fim = cx.update(|cx| {
                let sumiu = VISTA.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|t| t.elapsed() > SUMIU);
                let minimizada = window.update(cx, |_, w, _| rf_win::window::is_minimized(crate::look::window::hwnd_of(w))).unwrap_or(true);
                if sumiu || minimizada {
                    ATIVO.store(false, Ordering::Relaxed);
                    return true;
                }
                let _ = window.update(cx, |_, w, _| w.refresh());
                false
            });
            if fim {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todas() -> Vec<Situacao> {
        vec![
            Situacao::Desligado,
            Situacao::Entrando,
            Situacao::Conectado { ambiente: Ambiente::Prod },
            Situacao::Conectado { ambiente: Ambiente::Dev },
            Situacao::LoginExpirado,
            Situacao::SemRede,
            Situacao::Erro("HTTP 403".into()),
        ]
    }

    #[test]
    fn each_state_has_its_line_of_text() {
        crate::dock_page::while_turkish(|| {
            let linhas: Vec<String> = todas().iter().map(texto).collect();
            assert_eq!(
                linhas,
                [
                    "Devre dışı",
                    "Giriş yapılıyor… (tarayıcıda tamamlayın)",
                    "Bağlı · PROD",
                    "Bağlı · DEV",
                    "Oturum süresi doldu",
                    "Ağ yok · yeniden denenecek",
                    "Hata: HTTP 403",
                ]
            );
        });
    }

    #[test]
    fn the_button_follows_the_state() {
        assert_eq!(acao(&Situacao::Desligado), Some(Acao::Entrar));
        assert_eq!(acao(&Situacao::LoginExpirado), Some(Acao::Entrar));
        assert_eq!(acao(&Situacao::Erro("x".into())), Some(Acao::Entrar));
        assert_eq!(acao(&Situacao::Conectado { ambiente: Ambiente::Dev }), Some(Acao::Sair));
        assert_eq!(acao(&Situacao::SemRede), Some(Acao::Sair));
        assert_eq!(acao(&Situacao::Entrando), None, "while the browser is open there is nothing to press");
    }

    #[test]
    fn the_environment_is_prod_until_dev_is_chosen_and_survives_the_file() {
        assert_eq!(ambiente_de(&Settings::default()), Ambiente::Prod);
        assert_eq!(ambiente_de(&toml::from_str::<Settings>("theme = \"dark\"").unwrap()), Ambiente::Prod, "a file from before has no such key");
        for a in [Ambiente::Prod, Ambiente::Dev] {
            let s = Settings { betinhos_ambiente: a.chave().to_string(), ..Default::default() };
            let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
            assert_eq!(ambiente_de(&back), a);
        }
        // a word nobody wrote is the safe one (read only)
        assert_eq!(ambiente_de(&toml::from_str::<Settings>("betinhos_ambiente = \"staging\"").unwrap()), Ambiente::Prod);
    }

    #[test]
    fn every_text_of_the_page_has_its_english_pair() {
        let en: std::collections::HashMap<&str, &str> = crate::i18n_en::EN.iter().copied().collect();
        for k in [
            "Devre dışı",
            "Giriş yapılıyor… (tarayıcıda tamamlayın)",
            "Bağlı · {ambiente}",
            "Oturum süresi doldu",
            "Ağ yok · yeniden denenecek",
            "Hata: {msg}",
            "Ortam",
            "Giriş yap",
            "Çıkış yap",
            "Sistema Betinhos'un uyarılarını, Sistem kapalıyken bile zilde gösterir.",
            "PROD gerçek veridir (yalnız okunur); DEV deneme içindir.",
        ] {
            assert!(en.contains_key(k), "{k} has no English pair");
        }
        assert!(en["Bağlı · {ambiente}"].contains("{ambiente}") && en["Hata: {msg}"].contains("{msg}"), "the placeholders stay");
    }
}
