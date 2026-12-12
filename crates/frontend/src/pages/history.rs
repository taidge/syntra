// Cap each stack by the actual encoded bytes as well as the number of edits.
// Retaining encoded data avoids keeping dozens of expanded JSON trees alive.
#[derive(Clone)]
pub(super) struct History<T, const LIMIT: usize> {
    model: std::marker::PhantomData<T>,
    pub(super) entries: std::collections::VecDeque<Box<[u8]>>,
    pub(super) bytes: usize,
}

impl<T: serde::de::DeserializeOwned, const LIMIT: usize> History<T, LIMIT> {
    pub(super) fn push(&mut self, value: &impl serde::Serialize) {
        let data = serde_json::to_vec(value).expect("JSON document");
        self.bytes += data.len();
        self.entries.push_back(data.into_boxed_slice());
        while self.entries.len() > LIMIT
            || self.bytes > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
        {
            self.bytes -= self.entries.pop_front().unwrap().len();
        }
    }

    pub(super) fn pop(&mut self) -> Option<T> {
        let data = self.entries.pop_back()?;
        self.bytes -= data.len();
        Some(serde_json::from_slice(&data).expect("encoded history entry"))
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

impl<T, const LIMIT: usize> Default for History<T, LIMIT> {
    fn default() -> Self {
        Self {
            entries: Default::default(),
            bytes: 0,
            model: std::marker::PhantomData,
        }
    }
}
