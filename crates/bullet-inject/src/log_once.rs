use std::sync::{Mutex, PoisonError};

pub(crate) fn changed<T: PartialEq>(last: &Mutex<Option<T>>, current: T) -> bool {
    let mut slot = last.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.as_ref() == Some(&current) {
        return false;
    }
    *slot = Some(current);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_first_value_and_each_change_only() {
        let last = Mutex::new(None);
        assert!(changed(&last, 1));
        assert!(!changed(&last, 1));
        assert!(changed(&last, 2));
        assert!(!changed(&last, 2));
        assert!(changed(&last, 1));
    }
}
