use std::{collections::HashSet, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub severity: Severity,
    /// A short stable key for grouping, e.g. `unsupported-type`.
    pub kind: &'static str,
    /// The WebIDL item, e.g. `Element.querySelector`
    pub item: String,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Error => "error",
            Severity::Dropped => "dropped",
            Severity::Warning => "warning",
        };
        write!(
            f,
            "{severity}[{}] {}: {}",
            self.kind, self.item, self.message
        )
    }
}

pub struct DiagnosticsBuilder {
    diagnostics: Vec<Diagnostic>,
    seen: HashSet<Diagnostic>,
}

impl DiagnosticsBuilder {
    pub fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            seen: HashSet::new(),
        }
    }

    pub fn push(
        &mut self,
        severity: Severity,
        kind: &'static str,
        item: impl Into<String>,
        message: impl Into<String>,
    ) {
        let d = Diagnostic {
            severity,
            kind,
            item: item.into(),
            message: message.into(),
        };
        if self.seen.insert(d.clone()) {
            self.diagnostics.push(d);
        }
    }

    pub fn error(
        &mut self,
        kind: &'static str,
        item: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(Severity::Error, kind, item, message);
    }

    pub fn warning(
        &mut self,
        kind: &'static str,
        item: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(Severity::Warning, kind, item, message);
    }

    pub fn dropped(
        &mut self,
        kind: &'static str,
        item: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(Severity::Dropped, kind, item, message);
    }

    pub fn collect(self) -> Vec<Diagnostic> {
        self.diagnostics
    }
}
