use crate::change::SchemaChange;

#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    changes: Vec<SchemaChange>,
    /// The named schema each change belongs to, parallel to `changes`.
    schemas: Vec<Option<String>>,
    current_schema: Option<String>,
}

impl ChangeSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_change(&mut self, change: SchemaChange) {
        self.changes.push(change);
        self.schemas.push(self.current_schema.clone());
    }

    /// Sets the named schema that subsequently added changes belong to.
    pub fn set_schema(&mut self, schema_name: Option<&str>) {
        self.current_schema = schema_name.map(str::to_string);
    }

    /// Each change with the name of its schema, `None` for the default schema.
    pub fn entries(&self) -> impl Iterator<Item = (Option<&str>, &SchemaChange)> {
        self.schemas
            .iter()
            .map(Option::as_deref)
            .zip(self.changes.iter())
    }

    pub fn changes(&self) -> &[SchemaChange] {
        &self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn len(&self) -> usize {
        self.changes.len()
    }
}
