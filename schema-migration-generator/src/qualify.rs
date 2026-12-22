//! Schema qualification of the names in a `ChangeSet`.
//!
//! The diff records which schema each change belongs to but leaves names bare. Generators
//! first turn every name outside the default schema into `schema.name`, then derive
//! constraint and index names from the bare part, as the create path does.

use schema_diff::{ChangeSet, SchemaChange};
use schema_model::model::database_model::DatabaseModel;
use schema_model::model::table::Table;
use schema_model::model::types::DatabaseType;
use schema_model::model::view::View;

/// `name` without its schema.
pub(crate) fn bare(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// `object` in the same schema as `table_name`.
pub(crate) fn sibling(table_name: &str, object: &str) -> String {
    match table_name.rsplit_once('.') {
        Some((schema, _)) => format!("{schema}.{object}"),
        None => object.to_string(),
    }
}

/// `name` qualified with `schema`; the default schema (`None`) stays unqualified.
pub(crate) fn qualified(schema: Option<&str>, name: &str, database_type: DatabaseType) -> String {
    match schema {
        Some(s) if database_type == DatabaseType::SqlServer && s.eq_ignore_ascii_case("public") => {
            format!("dbo.{name}")
        }
        Some(s) => format!("{s}.{name}"),
        None => name.to_string(),
    }
}

pub(crate) fn find_table<'a>(model: &'a DatabaseModel, name: &str) -> Option<&'a Table> {
    model.find_table_by_qualified_name_checked(name)
}

/// False for a generic view that a same-named view specific to `database_type` overrides.
pub(crate) fn view_applies(
    model: &DatabaseModel,
    view: &View,
    database_type: DatabaseType,
) -> bool {
    match view.database_type() {
        Some(only) => only == database_type,
        None => !model
            .schemas()
            .iter()
            .filter(|s| s.schema_name() == view.schema_name())
            .flat_map(|s| s.all_views())
            .any(|v| {
                v.database_type() == Some(database_type)
                    && v.name().eq_ignore_ascii_case(view.name())
            }),
    }
}

pub(crate) fn qualify_change_set(change_set: &ChangeSet, database_type: DatabaseType) -> ChangeSet {
    let mut result = ChangeSet::new();
    for (schema, change) in change_set.entries() {
        let mut change = change.clone();
        match &mut change {
            SchemaChange::DropTable { table_name: name }
            | SchemaChange::AddColumn {
                table_name: name, ..
            }
            | SchemaChange::DropColumn {
                table_name: name, ..
            }
            | SchemaChange::ModifyColumn {
                table_name: name, ..
            }
            | SchemaChange::AddKey {
                table_name: name, ..
            }
            | SchemaChange::DropKey {
                table_name: name, ..
            }
            | SchemaChange::ModifyKeyCompression {
                table_name: name, ..
            }
            | SchemaChange::AddConstraint {
                table_name: name, ..
            }
            | SchemaChange::DropConstraint {
                table_name: name, ..
            }
            | SchemaChange::AddTrigger {
                table_name: name, ..
            }
            | SchemaChange::DropTrigger {
                table_name: name, ..
            }
            | SchemaChange::RegenerateTriggers { table_name: name }
            | SchemaChange::AddInitialData {
                table_name: name, ..
            }
            | SchemaChange::DropInitialData {
                table_name: name, ..
            }
            | SchemaChange::DropView {
                view_name: name, ..
            }
            | SchemaChange::DropFunction {
                function_name: name,
                ..
            }
            | SchemaChange::DropProcedure {
                procedure_name: name,
                ..
            } => *name = qualified(schema, name, database_type),
            SchemaChange::AddRelation { relation, .. }
            | SchemaChange::DropRelation { relation, .. } => {
                let from = qualified(schema, relation.from_table_name(), database_type);
                *relation = relation.with_from_table_name(from);
            }
            _ => {}
        }
        result.set_schema(schema);
        result.add_change(change);
    }
    result
}
