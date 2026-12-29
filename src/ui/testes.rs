//! Página de testes ao vivo: analógicos, botões, gatilhos, touchpad e movimento.
use super::desenho::{self, Quadro, Toques};
use super::porcento;
use crate::controle::Modelo;
use crate::controle::medidas::{Analogico, COLUNAS, DESVIO_BOM, LINHAS};
use crate::controle::relatorio::UM_G;
use crate::controle::trabalhador::{Foto, Pedido, Trabalhador};
use adw::gtk;
use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Alcance a partir do qual o jogo recebe praticamente o curso inteiro.
const ALCANCE_BOM: f32 = 0.9;

const EXTRAS: &str = ". L4, R4, PL e PR só chegam no modo D-input: com o receptor no PC, ligue o controle segurando B.";

struct Lado {
    quadro: Quadro<Analogico>,
    centro: gtk::Label,
    alcance: gtk::Label,
}

pub(super) struct Pagina {
    pub(super) raiz: gtk::ScrolledWindow,
    lados: [Lado; 2],
    fluxo: gtk::FlowBox,
    /// Teclas do controle mostrado, refeitas quando ele ou o modo muda.
    teclas: RefCell<(&'static [&'static str], Vec<gtk::Label>)>,
    grupo_botoes: adw::PreferencesGroup,
    grupo_gatilhos: adw::PreferencesGroup,
    gatilhos: [(gtk::LevelBar, adw::ActionRow); 2],
    toques: Quadro<Toques>,
    grupo_touch: adw::PreferencesGroup,
    movimento: adw::ActionRow,
}

impl Pagina {
    pub(super) fn nova(t: &Rc<Trabalhador>, estreita: &adw::Breakpoint) -> Self {
        let lados = ["Analógico esquerdo", "Analógico direito"].map(|nome| Lado {
            quadro: desenho::analogico(nome),
            centro: gtk::Label::new(None),
            alcance: gtk::Label::new(None),
        });
        let analogicos = gtk::Box::builder().spacing(24).homogeneous(true).build();
        for (lado, nome) in lados.iter().zip(["Esquerdo", "Direito"]) {
            let c = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
            c.append(&gtk::Label::builder().label(nome).css_classes(["heading"]).build());
            c.append(&lado.quadro.area);
            c.append(&lado.centro);
            c.append(&lado.alcance);
            analogicos.append(&c);
        }
        let zerar = gtk::Button::builder().label("Recomeçar").valign(gtk::Align::Center).build();
        let dele = Rc::clone(t);
        zerar.connect_clicked(move |_| dele.pedir(Pedido::ZerarMedidas));
        let grupo_analogicos = adw::PreferencesGroup::builder()
            .title("Analógicos")
            .description("Solte para medir o centro; gire pela borda para o alcance.")
            .header_suffix(&zerar)
            .build();
        grupo_analogicos.add(&analogicos);

        let fluxo = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(10)
            .column_spacing(6)
            .row_spacing(6)
            .build();
        let grupo_botoes = adw::PreferencesGroup::builder().title("Botões").build();
        grupo_botoes.add(&fluxo);

        let gatilhos = [(); 2].map(|()| {
            let nivel = gtk::LevelBar::builder().hexpand(true).valign(gtk::Align::Center).width_request(260).build();
            let linha = adw::ActionRow::new();
            linha.add_suffix(&nivel);
            (nivel, linha)
        });
        let movimento = adw::ActionRow::builder().title("Sensor de movimento").build();
        let grupo_gatilhos = adw::PreferencesGroup::new();
        for (_, linha) in &gatilhos {
            grupo_gatilhos.add(linha);
        }
        grupo_gatilhos.add(&movimento);

        let toques = desenho::touchpad();
        let grupo_touch = adw::PreferencesGroup::builder().title("Touchpad").build();
        grupo_touch.add(&toques.area);

        let raiz = super::colunas(
            estreita,
            &[grupo_analogicos.upcast_ref(), grupo_gatilhos.upcast_ref()],
            &[grupo_botoes.upcast_ref(), grupo_touch.upcast_ref()],
        );
        Self { raiz, lados, fluxo, teclas: RefCell::default(), grupo_botoes, grupo_gatilhos, gatilhos, toques, grupo_touch, movimento }
    }

    pub(super) fn atualizar(&self, foto: &Foto) {
        if !self.raiz.is_mapped() {
            return;
        }
        self.trocar_controle(foto);
        let m = &foto.medidas;
        for (lado, a) in self.lados.iter().zip([&m.esquerdo, &m.direito]) {
            lado.centro.set_label(&texto_do_centro(a));
            lado.alcance.set_label(&texto_do_alcance(a));
            lado.quadro.mostrar(a.clone());
        }
        for (i, tecla) in self.teclas.borrow().1.iter().enumerate() {
            let liga = |classe, sim| if sim { tecla.add_css_class(classe) } else { tecla.remove_css_class(classe) };
            liga("vista", m.vistos >> i & 1 == 1);
            liga("apertada", foto.entrada.botoes >> i & 1 == 1);
        }
        let faltam: Vec<_> = foto.botoes.iter().enumerate().filter(|(i, _)| m.vistos >> i & 1 == 0).map(|(_, b)| *b).collect();
        let texto = if faltam.is_empty() { "Todos responderam".to_owned() } else { format!("Faltam: {}", faltam.join(", ")) };
        let sem_extras = foto.modelo == Modelo::OitoBitDo && !foto.botoes.contains(&"L4");
        self.grupo_botoes.set_description(Some(&format!("{texto}{}", if sem_extras { EXTRAS } else { "" })));
        self.movimento.set_visible(foto.sensores);
        self.grupo_gatilhos.set_title(if foto.sensores { "Gatilhos e movimento" } else { "Gatilhos" });

        for ((nivel, linha), (agora, maximo)) in self.gatilhos.iter().zip([(foto.entrada.l2, m.l2_max), (foto.entrada.r2, m.r2_max)]) {
            nivel.set_value(f64::from(agora) / 255.0);
            linha.set_subtitle(&format!("Curso máximo visto: {}%", u32::from(maximo) * 100 / 255));
        }
        let [gx, gy, gz] = foto.entrada.giro;
        let g = foto.entrada.aceleracao.iter().map(|v| (f64::from(*v) / UM_G).powi(2)).sum::<f64>().sqrt();
        self.movimento.set_subtitle(&format!(
            "Giro {gx} {gy} {gz}. Gravidade {} g; parado deve ficar perto de 1.",
            format!("{g:.2}").replace('.', ",")
        ));

        let tocadas = m.touch.iter().flatten().filter(|t| **t).count();
        let dedos = if m.dois_dedos { "Dois dedos: respondeu" } else { "Toque também com dois dedos" };
        self.grupo_touch.set_description(Some(&format!("{tocadas} de {} áreas. {dedos}.", COLUNAS * LINHAS)));
        self.toques.mostrar(Toques { mapa: m.touch, dedos: foto.entrada.toques });
    }
}

impl Pagina {
    fn trocar_controle(&self, foto: &Foto) {
        let mut teclas = self.teclas.borrow_mut();
        if teclas.0 == foto.botoes {
            return;
        }
        self.fluxo.remove_all();
        let novas = foto.botoes.iter().map(|b| gtk::Label::builder().label(*b).css_classes(["tecla"]).build());
        *teclas = (foto.botoes, novas.inspect(|t| self.fluxo.insert(t, -1)).collect());
        for ((_, linha), nome) in self.gatilhos.iter().zip(&foto.botoes[6..8]) {
            linha.set_title(nome);
        }
        self.grupo_touch.set_visible(foto.modelo == Modelo::DualSense);
    }
}

pub(super) fn texto_do_centro(a: &Analogico) -> String {
    match a.desvio() {
        None => "Centro: solte o analógico".into(),
        Some(d) if d < DESVIO_BOM => format!("Centro bom: {} de desvio", porcento(d)),
        Some(d) => format!("⚠ Fora do centro: {} de desvio", porcento(d)),
    }
}

pub(super) fn texto_do_alcance(a: &Analogico) -> String {
    match a.menor_alcance() {
        None => "Alcance: gire pela borda".into(),
        Some(m) if m >= ALCANCE_BOM => format!("Alcance bom: mínimo de {}", porcento(m)),
        Some(m) => format!("⚠ Alcance curto: mínimo de {}", porcento(m)),
    }
}
