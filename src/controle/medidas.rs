//! O que se acumula das leituras para dar um veredito: repouso, volta completa, botões vistos e touchpad.
use super::relatorio::{Entrada, TOUCH_ALTURA, TOUCH_LARGURA};
use std::collections::VecDeque;

pub const SETORES: usize = 48;
pub const COLUNAS: usize = 12;
pub const LINHAS: usize = 6;
/// Cerca de meio segundo (250 leituras por segundo).
const JANELA: usize = 125;
/// Raio a partir do qual o setor conta para uma volta.
const BORDA: f32 = 0.8;
/// Desvio do centro, em fração do curso, que já se sente em jogo com zona morta pequena.
pub const DESVIO_BOM: f32 = 0.05;

/// Quanto o analógico pode tremer e ainda contar como parado: três passos do DualSense.
const TREMOR: f32 = 3.5 / 127.5;

#[derive(Debug, Clone)]
pub struct Analogico {
    janela: VecDeque<[f32; 2]>,
    pub posicao: [f32; 2],
    /// Onde parou da última vez que ficou quieto perto do centro.
    pub repouso: Option<[f32; 2]>,
    pub parado: bool,
    pub alcance: [f32; SETORES],
    volta: [bool; SETORES],
    pub voltas: u32,
}

impl Default for Analogico {
    fn default() -> Self {
        Self {
            janela: VecDeque::with_capacity(JANELA),
            posicao: [0.0; 2],
            repouso: None,
            parado: false,
            alcance: [0.0; SETORES],
            volta: [false; SETORES],
            voltas: 0,
        }
    }
}

impl Analogico {
    pub fn somar(&mut self, posicao: [f32; 2]) {
        self.posicao = posicao;
        if self.janela.len() == JANELA {
            self.janela.pop_front();
        }
        self.janela.push_back(posicao);
        let faixa = |i: usize| {
            let (min, max) = self.janela.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (p[i].min(a), p[i].max(b)));
            max - min
        };
        let [x, y] = self.posicao;
        let raio = x.hypot(y);
        self.parado = self.janela.len() == JANELA && faixa(0) <= TREMOR && faixa(1) <= TREMOR && raio < 0.4;
        if self.parado {
            #[expect(clippy::cast_precision_loss, reason = "a janela tem 125 leituras")]
            let media = |i: usize| self.janela.iter().map(|p| p[i]).sum::<f32>() / self.janela.len() as f32;
            self.repouso = Some([media(0), media(1)]);
        }
        if raio > 0.5 {
            let s = setor(x, y);
            self.alcance[s] = self.alcance[s].max(raio);
            self.volta[s] |= raio > BORDA;
            // 95% dos setores, como no DualShock Calibration GUI.
            if self.volta.iter().filter(|v| **v).count() * 100 >= SETORES * 95 {
                self.voltas += 1;
                self.volta = [false; SETORES];
            }
        }
    }

    pub fn desvio(&self) -> Option<f32> {
        self.repouso.map(|[x, y]| x.hypot(y))
    }

    /// Menor alcance da volta, quando todos os setores já foram visitados.
    pub fn menor_alcance(&self) -> Option<f32> {
        let menor = self.alcance.iter().copied().fold(f32::MAX, f32::min);
        (menor > 0.0).then_some(menor)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "ângulo normalizado em 0..1 vezes 48"
)]
fn setor(x: f32, y: f32) -> usize {
    let volta = y.atan2(x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
    ((volta * SETORES as f32) as usize).min(SETORES - 1)
}

#[derive(Debug, Clone, Default)]
pub struct Medidas {
    pub esquerdo: Analogico,
    pub direito: Analogico,
    pub vistos: u32,
    pub l2_max: u8,
    pub r2_max: u8,
    pub touch: [[bool; COLUNAS]; LINHAS],
    pub dois_dedos: bool,
}

impl Medidas {
    pub fn somar(&mut self, e: &Entrada) {
        self.esquerdo.somar(e.esquerdo);
        self.direito.somar(e.direito);
        self.vistos |= e.botoes;
        self.l2_max = self.l2_max.max(e.l2);
        self.r2_max = self.r2_max.max(e.r2);
        self.dois_dedos |= e.toques.iter().all(Option::is_some);
        for (x, y) in e.toques.iter().flatten() {
            let coluna = usize::from(*x) * COLUNAS / usize::from(TOUCH_LARGURA);
            let linha = usize::from(*y) * LINHAS / usize::from(TOUCH_ALTURA);
            self.touch[linha.min(LINHAS - 1)][coluna.min(COLUNAS - 1)] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::relatorio::eixo;
    use super::*;

    fn girar(sut: &mut Analogico, raio: f32) {
        for g in 0_u16..720 {
            let a = f32::from(g).to_radians() / 2.0;
            sut.somar([a.cos(), a.sin()].map(|v| raio * v));
        }
    }

    #[test]
    fn repouso_acha_o_desvio_do_controle_descalibrado() {
        let mut sut = Analogico::default();
        for _ in 0..JANELA {
            sut.somar([139, 123].map(eixo));
        }
        assert!(sut.parado);
        assert!((sut.repouso.unwrap()[0] - 0.09).abs() < 0.001);
        assert!(sut.desvio().unwrap() > DESVIO_BOM);
    }

    #[test]
    fn segurar_na_borda_nao_conta_como_repouso() {
        let mut sut = Analogico::default();
        for _ in 0..JANELA * 2 {
            sut.somar([255, 127].map(eixo));
        }
        assert!(!sut.parado);
        assert_eq!(sut.desvio(), None);
    }

    #[test]
    fn volta_completa_conta_uma_vez_e_curta_nao_conta() {
        let mut sut = Analogico::default();
        girar(&mut sut, 1.0);
        assert_eq!(sut.voltas, 1);
        assert!(sut.menor_alcance().unwrap() > 0.95);
        let mut curto = Analogico::default();
        girar(&mut curto, 0.7);
        assert_eq!(curto.voltas, 0);
        assert!((curto.menor_alcance().unwrap() - 0.7).abs() < 0.03);
    }

    #[test]
    fn touchpad_marca_os_cantos_sem_estourar() {
        let mut sut = Medidas::default();
        sut.somar(&Entrada { toques: [Some((0, 0)), Some((4095, 4095))], ..Entrada::default() });
        assert!(sut.touch[0][0] && sut.touch[LINHAS - 1][COLUNAS - 1] && sut.dois_dedos);
    }
}
