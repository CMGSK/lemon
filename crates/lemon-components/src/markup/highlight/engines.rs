use std::sync::{Arc, Mutex, PoisonError};

use gpui_kit::component::highlighter::SyntaxHighlighter;

const KEPT: usize = 3;

type Engine = Arc<Mutex<Option<SyntaxHighlighter>>>;

// Creating a highlighter takes up to 40 ms, and one holds up to 4 MiB.
#[derive(Clone, Default)]
pub(super) struct Engines(Arc<Mutex<Vec<(&'static str, Engine)>>>);

impl Engines {
    pub fn with<T>(
        &self,
        grammar: &'static str,
        run: impl FnOnce(&mut SyntaxHighlighter) -> T,
    ) -> T {
        let engine = self.latest(grammar);
        let mut engine = engine.lock().unwrap_or_else(PoisonError::into_inner);
        run(engine.get_or_insert_with(|| SyntaxHighlighter::new(grammar)))
    }

    fn latest(&self, grammar: &'static str) -> Engine {
        let mut engines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let engine = match engines.iter().position(|(name, _)| *name == grammar) {
            Some(index) => engines.remove(index).1,
            None => Engine::default(),
        };
        engines.push((grammar, engine.clone()));
        if engines.len() > KEPT {
            engines.remove(0);
        }
        engine
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Engines, KEPT};

    #[test]
    fn only_the_latest_languages_are_kept() {
        let engines = Engines::default();
        let rust = engines.latest("rust");
        engines.latest("go");
        engines.latest("c");
        assert!(Arc::ptr_eq(&rust, &engines.latest("rust")));

        engines.latest("bash");

        assert_eq!(engines.0.lock().unwrap().len(), KEPT);
        assert!(Arc::ptr_eq(&rust, &engines.latest("rust")));
    }
}
