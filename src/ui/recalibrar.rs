//! Recalibração do 8BitDo: ela acontece dentro do controle, comandada pelos botões dele. Aqui só se guia e se mede.
use super::desenho::{self, Quadro};
use super::linha;
use super::testes::{texto_do_alcance, texto_do_centro};
use crate::controle::medidas::Analogico;
use crate::controle::trabalhador::{Foto, Pedido, Trabalhador};
use adw::gtk;
use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Procedimento oficial: <https://support.8bitdo.com/faq/ultimate-2-wireless-controller.html>.
const PASSOS: [(&str, &str); 5] = [
    ("Abra a calibração", "Segure LB, RB, Menos e Mais por 8 segundos, até a luz de estado piscar"),
    ("Gire os analógicos", "Encoste os dois na borda e gire devagar, 2 ou 3 voltas"),
    ("Aperte os gatilhos", "Leve LT e RT devagar até o fundo, 2 ou 3 vezes"),
    ("Feche a calibração", "Aperte LB, RB, Menos e Mais juntos de novo"),
    ("Meça de novo", "Clique em Medir de novo, solte os analógicos e depois gire pela borda"),
];

pub(super) struct Pagina {
    pub(super) raiz: gtk::ScrolledWindow,
    quadros: [Quadro<Analogico>; 2],
    agora: [adw::ActionRow; 2],
    antes: [adw::ActionRow; 2],
    grupo_antes: adw::PreferencesGroup,
    gatilhos: [gtk::LevelBar; 2],
    ultima: Rc<RefCell<Option<[String; 2]>>>,
}

fn textos(a: &Analogico) -> String {
    format!("{}\n{}", texto_do_centro(a), texto_do_alcance(a))
}

impl Pagina {
    pub(super) fn nova(t: &Rc<Trabalhador>, estreita: &adw::Breakpoint) -> Self {
        let passos = adw::PreferencesGroup::builder()
            .title("Recalibrar analógicos e gatilhos")
            .description("A calibração fica gravada no controle e substitui a atual. O programa não consegue desfazê-la.")
            .build();
        for (i, (titulo, texto)) in PASSOS.iter().enumerate() {
            passos.add(&linha(&format!("{}. {titulo}", i + 1), texto, &[]));
        }

        let quadros = ["Analógico esquerdo", "Analógico direito"].map(desenho::analogico);
        let lado_a_lado = gtk::Box::builder().spacing(24).homogeneous(true).build();
        for q in &quadros {
            lado_a_lado.append(&q.area);
        }
        let medir = gtk::Button::builder().label("Medir de novo").valign(gtk::Align::Center).build();
        let medida = adw::PreferencesGroup::builder().title("Agora").header_suffix(&medir).build();
        medida.add(&lado_a_lado);
        let grupo_antes = adw::PreferencesGroup::builder().title("Medida anterior").visible(false).build();
        let [agora, antes] = [&medida, &grupo_antes].map(|grupo| {
            ["Esquerdo", "Direito"].map(|nome| {
                let l = linha(nome, "", &[]);
                grupo.add(&l);
                l
            })
        });
        let gatilhos = ["LT", "RT"].map(|nome| {
            let nivel = gtk::LevelBar::builder().hexpand(true).valign(gtk::Align::Center).width_request(260).build();
            let l = linha(nome, "", &[]);
            l.add_suffix(&nivel);
            medida.add(&l);
            nivel
        });

        let ultima: Rc<RefCell<Option<[String; 2]>>> = Rc::default();
        let (t, guardada, linhas, grupo) = (Rc::clone(t), Rc::clone(&ultima), antes.clone(), grupo_antes.clone());
        medir.connect_clicked(move |_| {
            if let Some(textos) = guardada.borrow().as_ref() {
                linhas.iter().zip(textos).for_each(|(l, texto)| l.set_subtitle(texto));
                grupo.set_visible(true);
            }
            t.pedir(Pedido::ZerarMedidas);
        });
        let raiz = super::colunas(estreita, &[medida.upcast_ref(), grupo_antes.upcast_ref()], &[passos.upcast_ref()]);
        Self { raiz, quadros, agora, antes, grupo_antes, gatilhos, ultima }
    }

    /// A medida anterior é do controle que estava ligado; com outro ela não serve.
    pub(super) fn esquecer(&self) {
        self.grupo_antes.set_visible(false);
        self.antes.iter().for_each(|l| l.set_subtitle(""));
    }

    pub(super) fn atualizar(&self, foto: &Foto) {
        if !self.raiz.is_mapped() {
            return;
        }
        let lados = [&foto.medidas.esquerdo, &foto.medidas.direito];
        for ((q, l), a) in self.quadros.iter().zip(&self.agora).zip(lados) {
            q.mostrar(a.clone());
            l.set_subtitle(&textos(a));
        }
        for (nivel, v) in self.gatilhos.iter().zip([foto.entrada.l2, foto.entrada.r2]) {
            nivel.set_value(f64::from(v) / 255.0);
        }
        *self.ultima.borrow_mut() = Some(lados.map(textos));
    }
}
