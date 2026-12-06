//! The arrow keys' vocabulary ([`Move`]) and the result list's selection ([`step_results`]). Pure.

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

    #[test]
    fn results_wrap_at_both_ends() {
        assert_eq!(step_results(0, true, 5), 4);
        assert_eq!(step_results(4, false, 5), 0);
        assert_eq!(step_results(2, false, 5), 3);
        assert_eq!(step_results(0, true, 0), 0);
    }
}
