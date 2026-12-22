//! Regenerates the generated triggers of the tables a migration touches. This runs after all
//! other changes, so the trigger bodies only ever see the final columns.

use std::io::Write;

use schema_model::model::database_model::DatabaseModel;
use schema_model::model::table::Table;
use schema_model::model::types::DatabaseType;
use schema_sql_generator::common::generator_context::BufferSink;
use schema_sql_generator::common::trigger_generator::TriggerGenerator;

use crate::error::MigrationGeneratorError;
use crate::qualify::find_table;

pub(crate) fn regenerate_triggers(
    trigger_generator: &dyn TriggerGenerator,
    trigger_buffer: &BufferSink,
    database_model: &DatabaseModel,
    database_type: DatabaseType,
    table_names: &[String],
    writer: &mut dyn Write,
) -> Result<(), MigrationGeneratorError> {
    let mut done: Vec<&Table> = Vec::new();
    for table in table_names
        .iter()
        .filter_map(|name| find_table(database_model, name))
    {
        if done.iter().any(|t| std::ptr::eq(*t, table)) {
            continue;
        }
        done.push(table);

        trigger_generator.output_triggers_for_table(table);
        let sql = trigger_buffer.take();
        let name = table.name().to_lowercase();
        // A trigger the table no longer needs has to be dropped explicitly.
        for event in ["delete", "update"] {
            let trigger = format!("{name}_{event}");
            if sql.contains(&format!("create trigger {trigger} ")) {
                continue;
            }
            let qualified_trigger = database_type.qualified_name(table.schema_name(), &trigger);
            if database_type == DatabaseType::SqlServer {
                writeln!(writer, "drop trigger if exists {qualified_trigger};")?;
                writeln!(writer, "go")?;
            } else {
                let qualified_table = table.fully_qualified_table_name(database_type);
                writeln!(
                    writer,
                    "drop trigger if exists {trigger} on {qualified_table} cascade;"
                )?;
                writeln!(writer, "drop function if exists {qualified_trigger}();")?;
            }
            writeln!(writer)?;
        }
        write!(writer, "{sql}")?;
    }
    Ok(())
}
