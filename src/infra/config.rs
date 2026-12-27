use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub database_url: String,
    pub redis_url: String,
    pub host: String,
    pub port: u16,
    pub webhook_base_url: Option<String>,
    /// Signs access tokens. At least 32 characters.
    pub jwt_secret: String,
    /// Protects TOTP secrets and keys the hashes of codes and ID numbers.
    /// Changing it breaks existing 2FA enrolments.
    pub app_encryption_key: String,
    /// DEV ONLY: return emailed codes in API responses.
    pub expose_dev_otps: bool,
    /// DEV ONLY: let users credit their own wallet.
    pub allow_simulated_deposits: bool,
    pub bootstrap_admin_email: Option<String>,
    pub bootstrap_admin_password: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, config::ConfigError> {
        dotenvy::dotenv().ok();

        let cfg: Self = config::Config::builder()
            .set_default("host", "0.0.0.0")?
            .set_default("port", 3000)?
            .set_default("database_url", "postgres://postgres:postgres@localhost:5432/payment_infra")?
            .set_default("redis_url", "redis://localhost:6379")?
            .set_default("expose_dev_otps", false)?
            .set_default("allow_simulated_deposits", false)?
            .add_source(config::Environment::default().separator("__"))
            .build()?
            .try_deserialize()?;

        if cfg.jwt_secret.len() < 32 || cfg.app_encryption_key.len() < 32 {
            return Err(config::ConfigError::Message(
                "JWT_SECRET and APP_ENCRYPTION_KEY must each be at least 32 characters".into(),
            ));
        }
        Ok(cfg)
    }
}
