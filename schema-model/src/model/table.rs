use crate::model::aggregation::Aggregation;
use crate::model::column::Column;
use crate::model::column_type::ColumnType;
use crate::model::constraint::Constraint;
use crate::model::initial_data::InitialData;
use crate::model::key::{Key, KeyColumn};
use crate::model::relation::Relation;
use crate::model::trigger::Trigger;
use crate::model::types::{BooleanMode, DatabaseType, KeyType, LockEscalation, TableOption};
use std::fmt;

#[derive(Debug, Clone)]
pub struct Table {
    schema_name: Option<String>,
    name: String,
    export_date_column: Option<String>,
    lock_escalation: LockEscalation,
    no_export: bool,
    columns: Vec<Column>,
    keys: Vec<Key>,
    indexes: Vec<Key>,
    relations: Vec<Relation>,
    reverse_relations: Vec<Relation>,
    triggers: Vec<Trigger>,
    constraints: Vec<Constraint>,
    initial_data: Vec<InitialData>,
    options: Vec<TableOption>,
    aggregations: Vec<Aggregation>,
}

impl Table {
    #[allow(clippy::too_many_arguments)]
    pub fn new<S: Into<String>>(
        schema_name: Option<S>,
        name: S,
        export_date_column: Option<S>,
        lock_escalation: LockEscalation,
        no_export: bool,
        columns: Vec<Column>,
        keys: Vec<Key>,
        indexes: Vec<Key>,
        relations: Vec<Relation>,
        triggers: Vec<Trigger>,
        constraints: Vec<Constraint>,
        initial_data: Vec<InitialData>,
        options: Vec<TableOption>,
        aggregations: Vec<Aggregation>,
    ) -> Self {
        Self {
            schema_name: schema_name.map(|s| s.into()),
            name: name.into(),
            export_date_column: export_date_column.map(|s| s.into()),
            lock_escalation,
            no_export,
            columns,
            keys,
            indexes,
            relations,
            reverse_relations: Vec::new(),
            triggers,
            constraints,
            initial_data,
            options,
            aggregations,
        }
    }

    pub fn schema_name(&self) -> Option<&str> {
        self.schema_name.as_deref()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn export_date_column(&self) -> Option<&str> {
        self.export_date_column.as_deref()
    }

    pub fn lock_escalation(&self) -> LockEscalation {
        self.lock_escalation
    }

    pub fn is_no_export(&self) -> bool {
        self.no_export
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    pub fn indexes(&self) -> &[Key] {
        &self.indexes
    }

    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }

    pub fn reverse_relations(&self) -> &[Relation] {
        &self.reverse_relations
    }

    pub fn triggers(&self) -> &[Trigger] {
        &self.triggers
    }

    pub fn constraints(&self) -> &[Constraint] {
        &self.constraints
    }

    pub fn initial_data(&self) -> &[InitialData] {
        &self.initial_data
    }

    pub fn options(&self) -> &[TableOption] {
        &self.options
    }

    pub fn aggregations(&self) -> &[Aggregation] {
        &self.aggregations
    }

    pub fn column(&self, column_name: &str) -> &Column {
        let lower = column_name.to_lowercase();
        self.columns
            .iter()
            .find(|c| c.name().to_lowercase() == lower)
            .unwrap_or_else(|| {
                panic!(
                    "Unable to locate a column with the name '{}' in table '{}'",
                    column_name, self.name
                )
            })
    }

    pub fn primary_key(&self) -> Option<&Key> {
        self.keys.iter().find(|k| k.key_type() == KeyType::Primary)
    }

    pub fn has_column(&self, column_name: &str) -> bool {
        let lower = column_name.to_lowercase();
        self.columns
            .iter()
            .any(|c| c.name().to_lowercase() == lower)
    }

    pub fn identity_column(&self) -> Option<&Column> {
        self.columns.iter().find(|c| {
            let t = c.column_type();
            matches!(t, ColumnType::Sequence | ColumnType::LongSequence)
        })
    }

    pub fn primary_key_columns(&self) -> Option<Vec<String>> {
        self.primary_key()
            .map(|k| k.columns().iter().map(|kc| kc.name().to_string()).collect())
    }

    pub fn has_option(&self, option: TableOption) -> bool {
        self.options.contains(&option)
    }

    pub fn has_column_constraints(&self, boolean_mode: BooleanMode) -> bool {
        self.columns
            .iter()
            .any(|c| c.needs_check_constraints(boolean_mode))
    }

    pub fn columns_with_check_constraints(&self, boolean_mode: BooleanMode) -> Vec<Column> {
        self.columns
            .iter()
            .filter(|c| c.needs_check_constraints(boolean_mode))
            .cloned()
            .collect()
    }

    pub fn column_relation(&self, column: &Column) -> Option<&Relation> {
        let name = column.name();
        self.relations
            .iter()
            .find(|r| r.from_column_name().eq_ignore_ascii_case(name))
    }

    pub fn fully_qualified_table_name(&self, database_type: DatabaseType) -> String {
        database_type.qualified_name(self.schema_name(), self.name())
    }

    /// The indexes needed on the referencing side of this table's foreign keys, which no
    /// supported database creates on its own: one per distinct set of referencing columns,
    /// skipping any already covered as the leading columns of the primary key, a unique key
    /// or an unfiltered index (or by an earlier entry in the result). Relations that create
    /// no constraint (`DoNothing`) need none. Empty once these have been added with
    /// [`Table::add_index`], so applying it twice is harmless.
    pub fn foreign_key_indexes(&self) -> Vec<Key> {
        let covers = |key: &Key, columns: &[String]| {
            key.filter().is_none()
                && key.columns().len() >= columns.len()
                && key
                    .columns()
                    .iter()
                    .zip(columns)
                    .all(|(key_column, column)| key_column.name().eq_ignore_ascii_case(column))
        };

        let mut indexes: Vec<Key> = Vec::new();
        for relation in self
            .relations
            .iter()
            .filter(|relation| relation.creates_foreign_key_constraint())
        {
            let columns: Vec<String> = relation
                .column_pairs()
                .iter()
                .map(|(from, _)| from.clone())
                .collect();
            let already_covered = self
                .keys
                .iter()
                .chain(&self.indexes)
                .chain(&indexes)
                .any(|key| covers(key, &columns));
            if !already_covered {
                indexes.push(Key::new(
                    KeyType::Index,
                    columns.iter().map(KeyColumn::new).collect(),
                ));
            }
        }
        indexes
    }

    pub fn add_index(&mut self, index: Key) {
        self.indexes.push(index);
    }

    pub fn add_reverse_relation(&mut self, relation: Relation) {
        self.reverse_relations.push(relation);
    }
}

impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.schema_name {
            Some(schema) => write!(f, "{}.{}", schema, self.name),
            None => write!(f, "{}", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::types::LockEscalation;

    fn sample_table() -> Table {
        Table::new(
            Some("schema"),
            "table",
            Option::<&str>::None,
            LockEscalation::Auto,
            false,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    #[test]
    fn constructor_and_basic_getters() {
        let t = sample_table();
        assert_eq!(t.schema_name().unwrap(), "schema");
        assert_eq!(t.name(), "table");
        assert_eq!(t.export_date_column(), None);
        assert_eq!(t.lock_escalation(), LockEscalation::Auto);
        assert!(!t.is_no_export());
        assert_eq!(format!("{}", t), "schema.table");
    }

    #[test]
    fn fully_qualified_table_name_uses_explicit_schema() {
        let t = sample_table();
        assert_eq!(
            t.fully_qualified_table_name(DatabaseType::Postgresql),
            "schema.table"
        );
        assert_eq!(
            t.fully_qualified_table_name(DatabaseType::SqlServer),
            "schema.table"
        );
        // SQLite has no schema concept, so an explicit schema is flattened into the name
        // rather than emitted as `schema.table` (which SQLite would parse as a reference to
        // an ATTACHed database).
        assert_eq!(
            t.fully_qualified_table_name(DatabaseType::Sqlite),
            "schema_table"
        );
    }

    #[test]
    fn column_and_has_column_are_unicode_case_insensitive() {
        use crate::builder::column::ColumnBuilder;

        let mut t = sample_table();
        t.columns
            .push(ColumnBuilder::new(Some("schema"), "ÉTAT", ColumnType::Varchar).build());

        // Same casing as stored.
        assert!(t.has_column("ÉTAT"));
        assert_eq!(t.column("ÉTAT").name(), "ÉTAT");

        // Differing case, non-ASCII: to_lowercase("ÉTAT") == "état", which must still match.
        assert!(t.has_column("état"));
        assert_eq!(t.column("état").name(), "ÉTAT");

        // Unknown column is still reported as absent, not found by accident.
        assert!(!t.has_column("nonexistent"));
    }

    #[test]
    fn fully_qualified_table_name_falls_back_to_default_schema() {
        let mut t = sample_table();
        t.schema_name = None;
        assert_eq!(
            t.fully_qualified_table_name(DatabaseType::Postgresql),
            "public.table"
        );
        assert_eq!(
            t.fully_qualified_table_name(DatabaseType::SqlServer),
            "dbo.table"
        );
        assert_eq!(t.fully_qualified_table_name(DatabaseType::Sqlite), "table");
    }
}
