//! `SYSTEM.CNF`: says which program the PS2 loads at power-on (`BOOT2`) and the
//! video mode. The program name is the disc code, which gives the region.

use crate::i18n::t;
use crate::iso::Image;
use crate::{Result, invalid};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCnf {
    /// Path of the program on the disc, like `SCUS_973.28`.
    pub boot: String,
    pub version: Option<String>,
    pub vmode: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    NorthAmerica,
    Europe,
    Japan,
    Asia,
    Korea,
    Unknown,
}

impl Region {
    pub fn name(self) -> &'static str {
        match self {
            Region::NorthAmerica => t("NTSC-U (América do Norte)", "NTSC-U (North America)"),
            Region::Europe => t("PAL (Europa)", "PAL (Europe)"),
            Region::Japan => t("NTSC-J (Japão)", "NTSC-J (Japan)"),
            Region::Asia => t("NTSC (Ásia)", "NTSC (Asia)"),
            Region::Korea => t("NTSC (Coreia)", "NTSC (Korea)"),
            Region::Unknown => t("desconhecida", "unknown"),
        }
    }
}

impl SystemCnf {
    pub fn parse(text: &str) -> Result<SystemCnf> {
        let mut boot = None;
        let mut version = None;
        let mut vmode = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().to_string();
            match key.trim().to_ascii_uppercase().as_str() {
                "BOOT2" => boot = Some(value),
                "VER" => version = Some(value),
                "VMODE" => vmode = Some(value),
                _ => {}
            }
        }
        let boot = boot.ok_or_else(|| {
            invalid(t(
                "o SYSTEM.CNF não tem BOOT2: não é um disco de PS2",
                "SYSTEM.CNF has no BOOT2: not a PS2 disc",
            ))
        })?;
        Ok(SystemCnf {
            boot: boot_path(&boot)?,
            version,
            vmode,
        })
    }

    pub fn read(image: &Image) -> Result<SystemCnf> {
        let entry = image.find("SYSTEM.CNF")?.ok_or_else(|| {
            invalid(t(
                "o disco não tem SYSTEM.CNF",
                "the disc has no SYSTEM.CNF",
            ))
        })?;
        SystemCnf::parse(&String::from_utf8_lossy(&image.read_file(&entry)?))
    }

    /// Disc code, like `SCUS-97328`.
    pub fn serial(&self) -> String {
        let name = self.boot.rsplit('/').next().unwrap_or_default();
        name.replace('_', "-").replace('.', "")
    }

    pub fn region(&self) -> Region {
        let serial = self.serial().to_ascii_uppercase();
        match serial.get(..4).unwrap_or_default() {
            "SCUS" | "SLUS" => Region::NorthAmerica,
            "SCES" | "SLES" | "SCED" | "SLED" => Region::Europe,
            "SCPS" | "SLPS" | "SLPM" | "SCPM" => Region::Japan,
            "SCAJ" | "SLAJ" => Region::Asia,
            "SCKA" | "SLKA" => Region::Korea,
            _ => Region::Unknown,
        }
    }
}

/// `cdrom0:\SCUS_973.28;1` vira `SCUS_973.28`.
fn boot_path(value: &str) -> Result<String> {
    let rest = value
        .get(..7)
        .filter(|device| device.eq_ignore_ascii_case("cdrom0:"))
        .map(|_| &value[7..])
        .ok_or_else(|| {
            invalid(crate::tr!(
                "BOOT2 não aponta para o disco: {value}",
                "BOOT2 does not point to the disc: {value}"
            ))
        })?;
    let path = rest
        .split(';')
        .next()
        .unwrap_or_default()
        .replace('\\', "/");
    let path = path.trim_matches('/');
    if path.is_empty() {
        return Err(invalid(crate::tr!(
            "BOOT2 sem programa: {value}",
            "BOOT2 without a program: {value}"
        )));
    }
    Ok(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn north_america() {
        let cnf =
            SystemCnf::parse("BOOT2 = cdrom0:\\SCUS_973.28;1\r\nVER = 1.00\r\nVMODE = NTSC\r\n")
                .unwrap();
        assert_eq!(cnf.boot, "SCUS_973.28");
        assert_eq!(cnf.version.as_deref(), Some("1.00"));
        assert_eq!(cnf.vmode.as_deref(), Some("NTSC"));
        assert_eq!(cnf.serial(), "SCUS-97328");
        assert_eq!(cnf.region(), Region::NorthAmerica);
    }

    #[test]
    fn europe_without_spaces_or_version() {
        let cnf = SystemCnf::parse("BOOT2=cdrom0:\\SCES_517.19\nVMODE=PAL\n").unwrap();
        assert_eq!(cnf.boot, "SCES_517.19");
        assert_eq!(cnf.region(), Region::Europe);
    }

    #[test]
    fn program_in_a_folder() {
        let cnf = SystemCnf::parse("boot2 = CDROM0:\\BIN\\SLPM_123.45;1\n").unwrap();
        assert_eq!(cnf.boot, "BIN/SLPM_123.45");
        assert_eq!(cnf.serial(), "SLPM-12345");
        assert_eq!(cnf.region(), Region::Japan);
    }

    #[test]
    fn asia_korea_and_unknown() {
        let region = |boot: &str| {
            SystemCnf::parse(&format!("BOOT2 = cdrom0:\\{boot};1"))
                .unwrap()
                .region()
        };
        assert_eq!(region("SCAJ_201.23"), Region::Asia);
        assert_eq!(region("SCKA_200.40"), Region::Korea);
        assert_eq!(region("GAME.ELF"), Region::Unknown);
    }

    #[test]
    fn playstation_one_disc_is_rejected() {
        assert!(SystemCnf::parse("BOOT = cdrom:\\SCUS_944.55;1\r\n").is_err());
    }

    #[test]
    fn boot_outside_the_disc_is_rejected() {
        assert!(SystemCnf::parse("BOOT2 = host0:game.elf").is_err());
        assert!(SystemCnf::parse("BOOT2 = cdrom0:\\;1").is_err());
    }
}
