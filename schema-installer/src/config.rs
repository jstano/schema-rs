use crate::error::SchemaInstallerError;
use schema_model::model::types::{BooleanMode, ForeignKeyMode};
use schema_sql_generator::common::generator_type::GeneratorType;
use std::path::PathBuf;

pub struct SchemaInstallerConfig {
    pub database_type: GeneratorType,
    pub connection_string: String,
    pub schema_file: Option<PathBuf>,
    pub boolean_mode: BooleanMode,
    pub foreign_key_mode: ForeignKeyMode,
    pub trust_server_certificate: bool,
    /// Opt-in: also create an index on the referencing columns of each foreign key.
    pub index_foreign_keys: bool,
}

pub struct SchemaInstallerConfigBuilder {
    database_type: Option<GeneratorType>,
    connection_string: Option<String>,
    schema_file: Option<PathBuf>,
    boolean_mode: BooleanMode,
    foreign_key_mode: ForeignKeyMode,
    trust_server_certificate: bool,
    index_foreign_keys: bool,
}

impl SchemaInstallerConfigBuilder {
    pub fn new() -> Self {
        Self {
            database_type: None,
            connection_string: None,
            schema_file: None,
            boolean_mode: BooleanMode::Native,
            foreign_key_mode: ForeignKeyMode::Relations,
            trust_server_certificate: false,
            index_foreign_keys: false,
        }
    }

    pub fn database_type(mut self, db_type: GeneratorType) -> Self {
        self.database_type = Some(db_type);
        self
    }

    pub fn connection_string(mut self, conn_str: String) -> Self {
        self.connection_string = Some(conn_str);
        self
    }

    pub fn schema_file(mut self, path: PathBuf) -> Self {
        self.schema_file = Some(path);
        self
    }

    pub fn boolean_mode(mut self, mode: BooleanMode) -> Self {
        self.boolean_mode = mode;
        self
    }

    pub fn foreign_key_mode(mut self, mode: ForeignKeyMode) -> Self {
        self.foreign_key_mode = mode;
        self
    }

    /// SQL Server only: skip TLS certificate verification (for self-signed certs).
    pub fn trust_server_certificate(mut self, trust: bool) -> Self {
        self.trust_server_certificate = trust;
        self
    }

    /// Create an index on the referencing columns of each foreign key that no existing key
    /// or index already covers (off by default).
    pub fn index_foreign_keys(mut self, index: bool) -> Self {
        self.index_foreign_keys = index;
        self
    }

    pub fn build(self) -> Result<SchemaInstallerConfig, SchemaInstallerError> {
        let database_type = self.database_type.ok_or_else(|| {
            SchemaInstallerError::InvalidConfiguration("database_type required".to_string())
        })?;
        let connection_string = self.connection_string.ok_or_else(|| {
            SchemaInstallerError::InvalidConfiguration("connection_string required".to_string())
        })?;

        if let Some(ref schema_file) = self.schema_file
            && !schema_file.exists()
        {
            return Err(SchemaInstallerError::SchemaFileNotFound(
                schema_file.display().to_string(),
            ));
        }

        Ok(SchemaInstallerConfig {
            database_type,
            connection_string,
            schema_file: self.schema_file,
            boolean_mode: self.boolean_mode,
            foreign_key_mode: self.foreign_key_mode,
            trust_server_certificate: self.trust_server_certificate,
            index_foreign_keys: self.index_foreign_keys,
        })
    }
}

impl Default for SchemaInstallerConfigBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builder() -> SchemaInstallerConfigBuilder {
        SchemaInstallerConfigBuilder::new()
            .database_type(GeneratorType::SqlServer)
            .connection_string("Server=localhost".to_string())
    }

    #[test]
    fn trust_server_certificate_defaults_to_false() {
        assert!(!builder().build().unwrap().trust_server_certificate);
    }

    #[test]
    fn trust_server_certificate_can_be_enabled() {
        assert!(
            builder()
                .trust_server_certificate(true)
                .build()
                .unwrap()
                .trust_server_certificate
        );
    }
}
