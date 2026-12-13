use serde::{Deserialize, Serialize};

/// Idiomas soportados por la interfaz y los mensajes de la app de PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Es,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Es, Lang::En];

    /// Idioma por defecto según las variables de entorno de locale del sistema.
    pub fn detect_system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Ok(value) = std::env::var(var) {
                let value = value.trim().to_lowercase();
                if value.is_empty() || value == "c" || value == "posix" {
                    continue;
                }
                return if value.starts_with("es") {
                    Lang::Es
                } else {
                    Lang::En
                };
            }
        }
        Lang::En
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
        }
    }

    /// Devuelve el texto en el idioma actual.
    pub fn pick(self, es: &'static str, en: &'static str) -> &'static str {
        match self {
            Lang::Es => es,
            Lang::En => en,
        }
    }
}

/// Formatea un mensaje en el idioma indicado: `tr!(lang, "hola {}", "hello {}", nombre)`.
/// Cada literal pasa por `format!`, así que las llaves literales deben escribirse `{{` y `}}`.
#[macro_export]
macro_rules! tr {
    ($lang:expr, $es:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $lang {
            $crate::i18n::Lang::Es => format!($es $(, $arg)*),
            $crate::i18n::Lang::En => format!($en $(, $arg)*),
        }
    };
}
