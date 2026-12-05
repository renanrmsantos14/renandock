//! The order of app names (the current language's alphabet, Turkish letters included), the letter headers between them and the flat
//! rows of a lettered list, plus the arrow keys' vocabulary ([`Move`]) and the result list's selection ([`step_results`]). Pure: names
//! in, rows out. The Start panel has no list of all apps any more (every app is reached through the search); the sorting and the rows
//! stay for the next tasks' cleanup (task 5) and for `examples/start_probe.rs`.

use std::cmp::Ordering;

use crate::apps::App;

/// The Turkish alphabet in the order of CLDR's `tr` collation.
const TURKISH: &str = "abcçdefgğhıijklmnoöpqrsştuüvwxyz";

/// What a character sorts as, ahead of letters: symbols, then digits, then letters in the alphabet's order.
fn rank(c: char, turkish: bool) -> u32 {
    let lower = fold_case(c, turkish);
    if let Some(i) = if turkish { TURKISH.chars().position(|a| a == lower) } else { None } {
        return 1_000 + i as u32;
    }
    if lower.is_ascii_digit() {
        return 500 + lower as u32 - '0' as u32;
    }
    if lower.is_alphabetic() {
        let base = strip_accent(lower);
        if base.is_ascii_lowercase() {
            // the same slots as the Turkish letters of the same name, so a Turkish `c` and a Turkish `ç` are neighbours too
            let i = if turkish { TURKISH.chars().position(|a| a == base).unwrap_or(0) } else { base as usize - 'a' as usize };
            return 1_000 + i as u32;
        }
        // another alphabet: after the Latin letters, by code point
        return 2_000 + lower as u32;
    }
    // spaces and punctuation, by code point, before the digits
    (lower as u32).min(499)
}

/// Lower case by the language's rules: in Turkish `I` is the dotless `ı` and `İ` is the dotted `i`.
fn fold_case(c: char, turkish: bool) -> char {
    match (c, turkish) {
        ('I', true) => 'ı',
        ('İ', _) => 'i',
        _ => c.to_lowercase().next().unwrap_or(c),
    }
}

/// A letter without its mark, for languages without that letter in their alphabet.
fn strip_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ı' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'ş' => 's',
        'ğ' => 'g',
        other => other,
    }
}

/// The sort key of a name: one rank per character. Names are compared by this first, so `Çalış` comes after `Cep` and before `Dosya`
/// in Turkish, and `ı` before `i`.
pub fn key(name: &str, turkish: bool) -> Vec<u32> {
    name.trim().chars().map(|c| rank(c, turkish)).collect()
}

/// The order of two names.
pub fn compare(a: &str, b: &str, turkish: bool) -> Ordering {
    key(a, turkish)
        .cmp(&key(b, turkish))
        // the same letters in a different case or with different marks: a stable, deterministic order
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        .then_with(|| a.cmp(b))
}

/// Sorts the apps by name in the language's order.
pub fn sort_apps(apps: &mut [App], turkish: bool) {
    // the keys are worked out once per app, not once per comparison (hundreds of apps, thousands of comparisons)
    apps.sort_by_cached_key(|a| (key(&a.name, turkish), a.name.to_lowercase(), a.name.clone()));
}

/// The header a name sits under: its first letter in capitals (`İ` and `I` are two headers in Turkish), `#` for digits, `&` for
/// everything else.
pub fn header_of(name: &str, turkish: bool) -> String {
    let Some(c) = name.trim().chars().next() else { return "&".into() };
    let r = rank(c, turkish);
    if (1_000..2_000).contains(&r) {
        let letter = if turkish { TURKISH.chars().nth((r - 1_000) as usize).unwrap_or(c) } else { char::from_u32('a' as u32 + r - 1_000).unwrap_or(c) };
        return upper(letter, turkish).to_string();
    }
    if r >= 2_000 {
        return c.to_uppercase().next().unwrap_or(c).to_string();
    }
    if (500..510).contains(&r) { "#".into() } else { "&".into() }
}

fn upper(c: char, turkish: bool) -> char {
    match (c, turkish) {
        ('i', true) => 'İ',
        ('ı', _) => 'I',
        _ => c.to_uppercase().next().unwrap_or(c),
    }
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Header(String),
    /// An app: its index in the sorted list.
    App(usize),
}

/// The rows for apps that are already sorted: a header before the first app of each letter.
pub fn rows(sorted: &[App], turkish: bool) -> Vec<Row> {
    let mut out = Vec::with_capacity(sorted.len() + 32);
    let mut last: Option<String> = None;
    for (i, a) in sorted.iter().enumerate() {
        let h = header_of(&a.name, turkish);
        if last.as_ref() != Some(&h) {
            out.push(Row::Header(h.clone()));
            last = Some(h);
        }
        out.push(Row::App(i));
    }
    out
}

// ---------------------------------------------------------------- the keyboard

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
}

/// A result list's selection after an up or down arrow, wrapping at both ends like the quick search does (`n` rows).
pub fn step_results(selected: usize, up: bool, n: usize) -> usize {
    if n == 0 {
        0
    } else if up {
        (selected + n - 1) % n
    } else {
        (selected + 1) % n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(names: &[&str]) -> Vec<App> {
        names.iter().enumerate().map(|(i, n)| App { name: (*n).into(), id: format!("id{i}") }).collect()
    }

    fn sorted_names(names: &[&str], turkish: bool) -> Vec<String> {
        let mut a = apps(names);
        sort_apps(&mut a, turkish);
        a.into_iter().map(|x| x.name).collect()
    }

    #[test]
    fn turkish_letters_sort_where_the_turkish_alphabet_puts_them() {
        // c < ç < d, g < ğ < h, h < ı < i, o < ö < p, s < ş < t, u < ü < v
        let got = sorted_names(&["Zip", "Şifre", "Sayaç", "Ürün", "Uygulama", "Çalış", "Cep", "Dosya", "Öğren", "Orman", "Ilık", "İzle", "Hesap", "Gül", "Ğ", "Pano"], true);
        assert_eq!(got, ["Cep", "Çalış", "Dosya", "Gül", "Ğ", "Hesap", "Ilık", "İzle", "Orman", "Öğren", "Pano", "Sayaç", "Şifre", "Uygulama", "Ürün", "Zip"]);
    }

    #[test]
    fn dotted_and_dotless_i_are_different_letters_in_turkish() {
        // ı (and the capital I) before i (and the capital İ)
        assert_eq!(compare("Işık", "İzle", true), Ordering::Less);
        assert_eq!(compare("ılık", "ilik", true), Ordering::Less);
        assert_eq!(compare("Isı", "İsim", true), Ordering::Less);
        // ... while in a language without the dotless letter I is just i
        assert_eq!(key("I", false), key("i", false));
        assert_ne!(key("I", true), key("i", true));
        assert_eq!(key("İ", true), key("i", true));
    }

    #[test]
    fn symbols_come_first_then_digits_then_letters_and_case_does_not_matter() {
        let got = sorted_names(&["zeta", "7-Zip", "Alpha", "(Beta)", "alpha2", "3D Builder", "Ábaküs"], true);
        assert_eq!(got, ["(Beta)", "3D Builder", "7-Zip", "Ábaküs", "Alpha", "alpha2", "zeta"]);
        assert_eq!(compare("alpha", "ALPHA", true), "alpha".cmp("ALPHA"), "only a tie-break by the exact text");
    }

    #[test]
    fn without_the_turkish_alphabet_accents_are_ignored_for_the_order() {
        let got = sorted_names(&["Zebra", "Çay", "Cep", "Écran", "Eda", "Öl", "Olu"], false);
        // ç sorts as c, é as e, ö as o: "Çay" is c-a-y, ahead of "Cep" (c-e-p)
        assert_eq!(got, ["Çay", "Cep", "Écran", "Eda", "Öl", "Olu", "Zebra"]);
    }

    #[test]
    fn headers_are_the_first_letter_in_capitals_with_the_turkish_ones_kept_apart() {
        assert_eq!(header_of("çalış", true), "Ç");
        assert_eq!(header_of("ışık", true), "I");
        assert_eq!(header_of("izle", true), "İ");
        assert_eq!(header_of("İzle", true), "İ");
        assert_eq!(header_of("şifre", true), "Ş");
        assert_eq!(header_of("ğ", true), "Ğ");
        assert_eq!(header_of("öğren", true), "Ö");
        assert_eq!(header_of("ürün", true), "Ü");
        assert_eq!(header_of("Chrome", true), "C");
        assert_eq!(header_of("7-Zip", true), "#");
        assert_eq!(header_of("(Beta)", true), "&");
        assert_eq!(header_of("  ", true), "&");
        // in a language without them they fold into the base letter
        assert_eq!(header_of("çay", false), "C");
        assert_eq!(header_of("izle", false), "I");
        assert_eq!(header_of("Éclair", false), "E");
        // another script is its own header
        assert_eq!(header_of("Яндекс", false), "Я");
    }

    #[test]
    fn a_header_comes_before_the_first_app_of_each_letter_and_each_letter_has_one_header() {
        let mut a = apps(&["Ayarlar", "Arşiv", "Çizim", "Cep", "Hesap Makinesi", "Işık", "İzle", "7-Zip"]);
        sort_apps(&mut a, true);
        let r = rows(&a, true);
        let headers: Vec<&str> = r.iter().filter_map(|x| if let Row::Header(h) = x { Some(h.as_str()) } else { None }).collect();
        assert_eq!(headers, ["#", "A", "C", "Ç", "H", "I", "İ"]);
        // every app appears once, in order, and the first row is a header
        let idx: Vec<usize> = r.iter().filter_map(|x| if let Row::App(i) = x { Some(*i) } else { None }).collect();
        assert_eq!(idx, (0..a.len()).collect::<Vec<_>>());
        assert!(matches!(r[0], Row::Header(_)));
        assert!(matches!(r[1], Row::App(0)));
        // a header never follows a header
        assert!(r.windows(2).all(|w| !(matches!(w[0], Row::Header(_)) && matches!(w[1], Row::Header(_)))));
        assert!(rows(&[], true).is_empty());
    }

    #[test]
    fn three_hundred_apps_sort_into_contiguous_letters() {
        // names built from the whole Turkish alphabet and some symbols; a header must never appear twice
        let letters: Vec<char> = TURKISH.chars().collect();
        let mut names = Vec::new();
        for i in 0..300 {
            let a = letters[(i * 7) % letters.len()];
            let b = letters[(i * 13 + 5) % letters.len()];
            names.push(format!("{}{}{}", a.to_uppercase(), b, i));
        }
        let mut a = apps(&names.iter().map(String::as_str).collect::<Vec<_>>());
        sort_apps(&mut a, true);
        let r = rows(&a, true);
        let mut seen = std::collections::HashSet::new();
        for row in &r {
            if let Row::Header(h) = row {
                assert!(seen.insert(h.clone()), "header {h} twice");
            }
        }
        assert!(a.windows(2).all(|w| compare(&w[0].name, &w[1].name, true) != Ordering::Greater));
    }

    #[test]
    fn results_wrap_at_both_ends() {
        assert_eq!(step_results(0, true, 5), 4);
        assert_eq!(step_results(4, false, 5), 0);
        assert_eq!(step_results(2, false, 5), 3);
        assert_eq!(step_results(0, true, 0), 0);
    }
}
