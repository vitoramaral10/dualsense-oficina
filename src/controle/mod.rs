//! Tudo que fala com os controles: protocolo, acesso, medidas, calibração e backup.
pub mod backup;
pub mod calibracao;
pub mod canal;
pub mod configuracao;
pub mod gamepad;
pub mod hid;
pub mod medidas;
pub mod relatorio;
pub mod trabalhador;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Modelo {
    #[default]
    DualSense,
    /// Calibra pelos próprios botões, sem comando do computador.
    OitoBitDo,
    /// Do Xbox 360 ao Series; só leitura e vibração.
    Xbox,
}

impl Modelo {
    pub const TODOS: [Self; 3] = [Self::DualSense, Self::OitoBitDo, Self::Xbox];

    pub fn nome(self) -> &'static str {
        match self {
            Self::DualSense => "DualSense",
            Self::OitoBitDo => "8BitDo Ultimate 2",
            Self::Xbox => "Xbox",
        }
    }
}
