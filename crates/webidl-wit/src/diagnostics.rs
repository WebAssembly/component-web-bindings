use std::fmt;

pub enum Severity {
    Error,
    Warning,
    Dropped,
}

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
}

impl DiagnosticsBuilder {
    pub fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
        }
    }

    pub fn collect(self) -> Vec<Diagnostic> {
        self.diagnostics
    }
}
