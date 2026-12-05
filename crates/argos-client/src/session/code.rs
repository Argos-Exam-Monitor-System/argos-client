//! Código da sessão digitado pelo aluno na página do código.
//!
//! O formato oficial é definido na T13 (backend); até lá vale o do exemplo do OpenAPI,
//! `K7M2QX`: seis letras ou dígitos. A validação aqui só pega erro de digitação;
//! quem decide se o código vale é a API, no pedido de ingresso (T24).

use std::fmt;

/// Quantidade de caracteres do código. Trocar aqui quando a T13 fechar o formato.
pub const CODE_LENGTH: usize = 6;

/// Código já normalizado: maiúsculas, sem espaços nas pontas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCode(String);

/// Por que o código digitado não tem o formato esperado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CodeError {
    #[error("Digite o código da sessão.")]
    Empty,
    #[error("O código tem {CODE_LENGTH} caracteres.")]
    WrongLength,
    #[error("O código só tem letras sem acento e números.")]
    InvalidCharacter,
}

impl SessionCode {
    /// Valida e normaliza o que o aluno digitou. Aceita minúsculas e espaços nas pontas.
    pub fn parse(input: &str) -> Result<Self, CodeError> {
        let code = input.trim().to_ascii_uppercase();
        if code.is_empty() {
            return Err(CodeError::Empty);
        }
        if !code.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(CodeError::InvalidCharacter);
        }
        if code.len() != CODE_LENGTH {
            return Err(CodeError::WrongLength);
        }
        Ok(Self(code))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_openapi_example() {
        assert_eq!(
            SessionCode::parse("K7M2QX").map(|c| c.to_string()),
            Ok("K7M2QX".into())
        );
    }

    #[test]
    fn normalizes_case_and_surrounding_spaces() {
        assert_eq!(
            SessionCode::parse("  k7m2qx\n").map(|c| c.to_string()),
            Ok("K7M2QX".into())
        );
    }

    #[test]
    fn empty_or_blank_is_empty() {
        assert_eq!(SessionCode::parse(""), Err(CodeError::Empty));
        assert_eq!(SessionCode::parse("   "), Err(CodeError::Empty));
    }

    #[test]
    fn wrong_length_is_rejected() {
        assert_eq!(SessionCode::parse("K7M2Q"), Err(CodeError::WrongLength));
        assert_eq!(SessionCode::parse("K7M2QXA"), Err(CodeError::WrongLength));
    }

    #[test]
    fn symbols_accents_and_inner_spaces_are_rejected() {
        assert_eq!(
            SessionCode::parse("K7-2QX"),
            Err(CodeError::InvalidCharacter)
        );
        assert_eq!(
            SessionCode::parse("K7 2QX"),
            Err(CodeError::InvalidCharacter)
        );
        assert_eq!(
            SessionCode::parse("ÁBCDEF"),
            Err(CodeError::InvalidCharacter)
        );
    }
}
