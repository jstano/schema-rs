pub mod auto_name;
pub mod check_constraint;
pub mod default_constraint;
pub mod error;
pub mod generator_factory;
pub mod migration_generator;
pub mod postgresql;
mod qualify;
pub mod source;
pub mod sqlite;
pub mod sqlserver;
mod triggers;

pub use auto_name::{generate_migration_filename, generate_migration_path};
pub use error::MigrationGeneratorError;
pub use generator_factory::{create_generator, create_generator_with_versions};
pub use migration_generator::MigrationGenerator;

#[cfg(test)]
mod tests;
