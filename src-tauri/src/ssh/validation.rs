use crate::error::AppError;

pub fn validate_hostname(host: &str) -> Result<(), AppError> {
    if host.is_empty() || host.len() > 253 {
        return Err(AppError::InvalidPath("SSH host length invalid".into()));
    }
    if host.starts_with('-') {
        return Err(AppError::InvalidPath(
            "SSH host cannot start with '-'".into(),
        ));
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
    {
        return Err(AppError::InvalidPath(format!(
            "SSH host contains invalid characters: {host}"
        )));
    }
    Ok(())
}

pub fn validate_username(user: &str) -> Result<(), AppError> {
    if user.is_empty() || user.len() > 64 {
        return Err(AppError::InvalidPath("SSH username length invalid".into()));
    }
    if user.starts_with('-') {
        return Err(AppError::InvalidPath(
            "SSH username cannot start with '-'".into(),
        ));
    }
    if !user
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(AppError::InvalidPath(format!(
            "SSH username contains invalid characters: {user}"
        )));
    }
    Ok(())
}

pub fn validate_port(port: u16) -> Result<(), AppError> {
    if port == 0 {
        return Err(AppError::InvalidPath("SSH port must be >= 1".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ssh_option_and_shell_injection() {
        assert!(validate_hostname("-oProxyCommand=id").is_err());
        assert!(validate_hostname("host;rm -rf /").is_err());
        assert!(validate_hostname("host name").is_err());
        assert!(validate_username("-evil").is_err());
        assert!(validate_username("user$(id)").is_err());
        assert!(validate_port(0).is_err());

        assert!(validate_hostname("127.0.0.1").is_ok());
        assert!(validate_hostname("staging.example-internal.local").is_ok());
        assert!(validate_username("deploy_user").is_ok());
        assert!(validate_port(2222).is_ok());
    }
}
