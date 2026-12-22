use std::collections::HashMap;
use std::sync::Arc;

use code_index_core::{Page, Result, Symbols};
use rayon::prelude::*;

pub struct Pages<'a> {
    pub symbols: &'a Symbols<'a>,
    known: HashMap<String, Option<Arc<Page>>>,
}

impl<'a> Pages<'a> {
    pub fn new(symbols: &'a Symbols<'a>) -> Self {
        Self {
            symbols,
            known: HashMap::new(),
        }
    }

    pub fn load(&mut self, paths: &[&str]) -> Result<()> {
        let mut paths: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|path| !self.known.contains_key(*path))
            .collect();
        paths.sort_unstable();
        paths.dedup();
        let symbols = self.symbols;
        let pages: Vec<_> = paths
            .par_iter()
            .map(|path| Ok(((*path).to_owned(), symbols.page(path)?.map(Arc::new))))
            .collect::<Result<_>>()?;
        self.known.extend(pages);
        Ok(())
    }

    pub fn get(&mut self, path: &str) -> Result<Option<Arc<Page>>> {
        self.load(&[path])?;
        Ok(self.known.get(path).cloned().flatten())
    }

    pub fn cached(&self, path: &str) -> Option<&Page> {
        self.known.get(path)?.as_deref()
    }
}
