//! Acha o DualSense e conversa com ele pelo hidraw.
use super::calibracao::Canal;
use super::relatorio::Saida;
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub enum Achado {
    Nenhum,
    /// Pareado por Bluetooth: calibrar e acionar exigem o cabo.
    SoBluetooth,
    SemPermissao,
    Aberto(Dispositivo),
}

pub struct Dispositivo {
    arquivo: File,
    descritor: Vec<u8>,
    /// Endereço do controle, usado para separar os backups.
    pub endereco: String,
}

/// Onde há um DualSense, mesmo sem permissão para abrir.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Presenca {
    pub cabo: bool,
    pub bluetooth: bool,
}

impl Presenca {
    pub fn alguma(self) -> bool {
        self.cabo || self.bluetooth
    }
}

pub fn presenca() -> Presenca {
    let mut p = Presenca::default();
    for e in fs::read_dir("/sys/class/hidraw").into_iter().flatten().flatten() {
        let uevent = fs::read_to_string(e.path().join("device/uevent")).unwrap_or_default();
        p.cabo |= uevent.lines().any(|l| l == "HID_ID=0003:0000054C:00000CE6");
        p.bluetooth |= uevent.lines().any(|l| l == "HID_ID=0005:0000054C:00000CE6");
    }
    p
}

/// Procura no sysfs; no cabo tem prioridade sobre Bluetooth.
pub fn procurar() -> Result<Achado> {
    let mut bluetooth = false;
    for entrada in fs::read_dir("/sys/class/hidraw").into_iter().flatten().flatten() {
        let Ok(uevent) = fs::read_to_string(entrada.path().join("device/uevent")) else { continue };
        let campo = |nome: &str| uevent.lines().find_map(|l| l.strip_prefix(nome)?.strip_prefix('='));
        match campo("HID_ID") {
            Some("0005:0000054C:00000CE6") => bluetooth = true,
            Some("0003:0000054C:00000CE6") => {
                let caminho = PathBuf::from("/dev").join(entrada.file_name());
                return match abrir(&caminho) {
                    Ok(arquivo) => Ok(Achado::Aberto(Dispositivo {
                        arquivo,
                        descritor: fs::read(entrada.path().join("device/report_descriptor")).context("ler o descritor do controle")?,
                        endereco: campo("HID_UNIQ").unwrap_or("sem-endereco").to_owned(),
                    })),
                    Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(Achado::SemPermissao),
                    Err(e) => Err(e).with_context(|| format!("abrir {}", caminho.display())),
                };
            }
            _ => {}
        }
    }
    Ok(if bluetooth { Achado::SoBluetooth } else { Achado::Nenhum })
}

pub(crate) fn abrir(caminho: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(caminho)
}

/// Espera haver o que ler (ou o outro lado fechar). `false` quando o prazo acaba antes.
pub(crate) fn esperar(origem: &impl AsRawFd, prazo: Duration) -> std::io::Result<bool> {
    let mut p = libc::pollfd { fd: origem.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    let ms = i32::try_from(prazo.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: `p` é um pollfd válido e exclusivo durante a chamada, e o tamanho passado é 1.
    match unsafe { libc::poll(&raw mut p, 1, ms) } {
        n if n >= 0 => Ok(n > 0),
        _ => match std::io::Error::last_os_error() {
            e if e.kind() == ErrorKind::Interrupted => Ok(false),
            e => Err(e),
        },
    }
}

impl Dispositivo {
    /// Próximo relatório de entrada, ou `None` se nada chegou no prazo.
    pub fn ler(&mut self, prazo: Duration, buf: &mut [u8; 64]) -> Result<Option<usize>> {
        if !esperar(&self.arquivo, prazo)? {
            return Ok(None);
        }
        match self.arquivo.read(buf) {
            Ok(0) => bail!("controle desconectado"),
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn escrever(&mut self, saida: &Saida) -> Result<()> {
        self.arquivo.write_all(saida).context("enviar comando ao controle")
    }

    fn recurso(&self, numero: u8, buf: &mut [u8]) -> Result<usize> {
        ensure!(buf.len() < 1 << 14, "relatório grande demais");
        // _IOC(READ | WRITE, 'H', numero, tamanho)
        let pedido = 3 << 30 | (buf.len() as libc::c_ulong) << 16 | libc::c_ulong::from(b'H') << 8 | libc::c_ulong::from(numero);
        // SAFETY: o pedido leva o tamanho exato de `buf`, então o kernel só lê e escreve dentro dele.
        let n = unsafe { libc::ioctl(self.arquivo.as_raw_fd(), pedido, buf.as_mut_ptr()) };
        usize::try_from(n).map_err(|_| std::io::Error::last_os_error().into())
    }

    /// Versão de atualização do firmware (relatório 0x20).
    pub fn versao(&mut self) -> Result<u16> {
        let r = self.receber(0x20)?;
        Ok(u16::from_le_bytes([r[44], r[45]]))
    }
}

impl Canal for Dispositivo {
    fn enviar(&mut self, id: u8, dados: &[u8]) -> Result<()> {
        let tamanho = tamanho_do_recurso(&self.descritor, id).with_context(|| format!("o controle não tem o relatório {id:#04x}"))?;
        ensure!(dados.len() <= tamanho, "comando {id:#04x} maior que o relatório");
        let mut buf = vec![0; 1 + tamanho];
        buf[0] = id;
        buf[1..=dados.len()].copy_from_slice(dados);
        self.recurso(0x06, &mut buf).with_context(|| format!("enviar {id:#04x}"))?;
        Ok(())
    }

    fn receber(&mut self, id: u8) -> Result<[u8; 64]> {
        let mut buf = [0; 64];
        buf[0] = id;
        self.recurso(0x07, &mut buf).with_context(|| format!("ler {id:#04x}"))?;
        Ok(buf)
    }
}

/// Bytes de dados do relatório de recurso `id`, segundo o descritor HID.
fn tamanho_do_recurso(descritor: &[u8], id: u8) -> Option<usize> {
    let (mut i, mut tamanho, mut quantos, mut atual, mut bits) = (0, 0_usize, 0_usize, 0, 0_usize);
    while let Some(&prefixo) = descritor.get(i) {
        let n = [0, 1, 2, 4][usize::from(prefixo & 3)];
        let valor = descritor.get(i + 1..i + 1 + n)?.iter().rev().fold(0_usize, |a, b| a << 8 | usize::from(*b));
        match prefixo & 0xFC {
            0x74 => tamanho = valor,
            0x84 => atual = valor,
            0x94 => quantos = valor,
            0xB0 if atual == usize::from(id) => bits += tamanho.checked_mul(quantos)?,
            _ => {}
        }
        i += 1 + n;
    }
    (bits > 0).then_some(bits.div_ceil(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tamanho_sai_do_descritor_e_separa_os_relatorios() {
        // Report Size 8; id 0x80, 63 bytes, Feature; id 0x82, 9 bytes, Feature; id 0x01, 5 bytes, Input.
        let d = [0x75, 8, 0x85, 0x80, 0x95, 63, 0xB1, 2, 0x85, 0x82, 0x95, 9, 0xB1, 2, 0x85, 1, 0x95, 5, 0x81, 2, 0xC0];
        assert_eq!([0x80, 0x82, 0x01, 0x99].map(|id| tamanho_do_recurso(&d, id)), [Some(63), Some(9), None, None]);
        assert_eq!(tamanho_do_recurso(&[0x76, 1], 0), None);
    }
}
