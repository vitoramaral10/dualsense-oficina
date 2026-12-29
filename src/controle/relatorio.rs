//! Formato dos relatórios USB do DualSense (0x01 de entrada, 0x02 de saída).

/// Nome de cada botão; a posição é o bit em [`Entrada::botoes`].
pub const BOTOES: [&str; 19] = [
    "Quadrado",
    "X",
    "Círculo",
    "Triângulo",
    "L1",
    "R1",
    "L2",
    "R2",
    "Create",
    "Options",
    "L3",
    "R3",
    "PS",
    "Touchpad",
    "Mudo",
    "Cima",
    "Direita",
    "Baixo",
    "Esquerda",
];

/// Um g no acelerômetro.
pub const UM_G: f64 = 8192.0;
pub const TOUCH_LARGURA: u16 = 1920;
pub const TOUCH_ALTURA: u16 = 1080;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Carga {
    #[default]
    Descarregando,
    Carregando,
    Cheia,
    Problema,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Entrada {
    /// Eixos de -1 a 1; para baixo é positivo.
    pub esquerdo: [f32; 2],
    pub direito: [f32; 2],
    pub l2: u8,
    pub r2: u8,
    pub botoes: u32,
    pub giro: [i16; 3],
    pub aceleracao: [i16; 3],
    pub toques: [Option<(u16, u16)>; 2],
    pub bateria: u8,
    pub carga: Carga,
    pub fone: bool,
    pub mic_externo: bool,
    pub mudo: bool,
}

/// Eixo bruto para -1..1.
pub fn eixo(v: u8) -> f32 {
    (f32::from(v) - 127.5) / 127.5
}

/// De 0 a 7 em sentido horário a partir de cima (outro valor é solto) para os bits cima, direita, baixo e esquerda.
pub fn direcional(v: u8) -> u32 {
    match v {
        0 => 0b0001,
        1 => 0b0011,
        2 => 0b0010,
        3 => 0b0110,
        4 => 0b0100,
        5 => 0b1100,
        6 => 0b1000,
        7 => 0b1001,
        _ => 0,
    }
}

/// Lê o relatório 0x01 do cabo; `None` para qualquer outro.
pub fn ler_entrada(r: &[u8]) -> Option<Entrada> {
    if r.len() < 55 || r[0] != 1 {
        return None;
    }
    let i16_em = |i: usize| i16::from_le_bytes([r[i], r[i + 1]]);
    let toque = |i: usize| {
        (r[i] & 0x80 == 0)
            .then(|| (u16::from(r[i + 1]) | u16::from(r[i + 2] & 15) << 8, u16::from(r[i + 2] >> 4) | u16::from(r[i + 3]) << 4))
    };
    let carga = match r[53] >> 4 {
        0 => Carga::Descarregando,
        1 => Carga::Carregando,
        2 => Carga::Cheia,
        _ => Carga::Problema,
    };
    Some(Entrada {
        esquerdo: [eixo(r[1]), eixo(r[2])],
        direito: [eixo(r[3]), eixo(r[4])],
        l2: r[5],
        r2: r[6],
        botoes: u32::from(r[8] >> 4) | u32::from(r[9]) << 4 | u32::from(r[10] & 7) << 12 | direcional(r[8] & 15) << 15,
        giro: [i16_em(16), i16_em(18), i16_em(20)],
        aceleracao: [i16_em(22), i16_em(24), i16_em(26)],
        toques: [toque(33), toque(37)],
        bateria: if carga == Carga::Cheia { 100 } else { ((r[53] & 15) * 10 + 5).min(100) },
        carga,
        fone: r[54] & 1 != 0,
        mic_externo: r[54] & 2 != 0,
        mudo: r[54] & 4 != 0,
    })
}

pub const TAMANHO_SAIDA: usize = 48;
pub type Saida = [u8; TAMANHO_SAIDA];

/// Monta o relatório 0x02; cada campo é (posição depois do id, valor).
fn montar(campos: &[(usize, u8)]) -> Saida {
    let mut r = [0; TAMANHO_SAIDA];
    r[0] = 2;
    for &(i, v) in campos {
        r[1 + i] = v;
    }
    r
}

/// `vibracao_nova`: firmware 2.24 ou mais novo usa outro bit para o modo de vibração.
pub fn vibrar(esquerda: u8, direita: u8, vibracao_nova: bool) -> Saida {
    let (modo, modo2) = if vibracao_nova { (0x02, 0x04) } else { (0x03, 0) };
    montar(&[(0, modo), (2, direita), (3, esquerda), (38, modo2)])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gatilho {
    L2,
    R2,
}

pub fn resistencia(gatilho: Gatilho, duro: bool) -> Saida {
    let (libera, base) = match gatilho {
        Gatilho::R2 => (0x04, 10),
        Gatilho::L2 => (0x08, 21),
    };
    let mut r = montar(&[(0, libera), (base, 0x05)]);
    if duro {
        // Modo 0x21: força máxima (7) nas zonas 2 a 9 do curso.
        let zonas: u16 = 0x3FC;
        let forcas: u32 = (2..10).fold(0, |a, i| a | 7 << (3 * i));
        r[1 + base] = 0x21;
        r[2 + base..4 + base].copy_from_slice(&zonas.to_le_bytes());
        r[4 + base..8 + base].copy_from_slice(&forcas.to_le_bytes());
    }
    r
}

pub fn luz(r: u8, g: u8, b: u8) -> Saida {
    montar(&[(1, 0x04), (44, r), (45, g), (46, b)])
}

/// Abre o microfone e manda o som para o fone ou para o alto-falante.
pub fn audio(fone: bool) -> Saida {
    let (volume, rota) = if fone { ((4, 0x50), 0x00) } else { ((5, 0x64), 0x30) };
    let libera = if fone { 0x10 } else { 0x20 };
    montar(&[(0, libera | 0x40 | 0x80), (1, 0x03), volume, (6, 0x40), (7, rota), (8, 0), (9, 0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solto() -> [u8; 64] {
        let mut r = [0; 64];
        r[0] = 1;
        r[1..5].fill(127);
        r[8] = 8;
        (r[33], r[37]) = (0x80, 0x80);
        r
    }

    #[test]
    fn cada_bit_vira_o_botao_certo() {
        for (byte, bits, quer) in [
            (8, 0x18, "Quadrado"),
            (8, 0x28, "X"),
            (8, 0x88, "Triângulo"),
            (9, 0x01, "L1"),
            (9, 0x08, "R2"),
            (9, 0x80, "R3"),
            (10, 0x01, "PS"),
            (10, 0x04, "Mudo"),
            (8, 0x00, "Cima"),
            (8, 0x06, "Esquerda"),
        ] {
            let mut r = solto();
            r[byte] = bits;
            let e = ler_entrada(&r).unwrap();
            let nomes: Vec<_> = BOTOES.iter().enumerate().filter(|(i, _)| e.botoes >> i & 1 == 1).map(|(_, n)| *n).collect();
            assert_eq!(nomes, [quer]);
        }
        assert_eq!(ler_entrada(&solto()).unwrap().botoes, 0);
    }

    #[test]
    fn toque_junta_os_doze_bits_de_cada_eixo() {
        let mut r = solto();
        r[33..37].copy_from_slice(&[5, 0x7F, 0x77, 0x43]);
        assert_eq!(ler_entrada(&r).unwrap().toques, [Some((1919, 1079)), None]);
    }

    #[test]
    fn recusa_relatorio_curto_ou_de_bluetooth() {
        assert_eq!(ler_entrada(&solto()[..20]), None);
        let mut r = solto();
        r[0] = 0x31;
        assert_eq!(ler_entrada(&r), None);
    }

    #[test]
    fn le_bateria_e_entrada_de_fone() {
        let mut r = solto();
        (r[53], r[54]) = (0x18, 0b101);
        let e = ler_entrada(&r).unwrap();
        assert_eq!((e.bateria, e.carga, e.fone, e.mic_externo, e.mudo), (85, Carga::Carregando, true, false, true));
    }

    #[test]
    fn gatilho_duro_e_solto_ficam_no_bloco_do_lado_certo() {
        // Os mesmos bytes que endureceram o L2 e o R2 no controle real.
        assert_eq!(resistencia(Gatilho::R2, true)[11..18], [0x21, 0xFC, 0x03, 0xC0, 0xFF, 0xFF, 0x3F]);
        assert_eq!(resistencia(Gatilho::L2, true)[22], 0x21);
        assert_eq!(resistencia(Gatilho::L2, false)[22..29], [0x05, 0, 0, 0, 0, 0, 0]);
    }
}
