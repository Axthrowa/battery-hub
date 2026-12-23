// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What the tray process says on its own: toasts, the tooltip, the phone.
//!
//! The panel's strings live in `src/i18n/lang/*.ts`; these are the few the
//! tray raises with the window closed, so they cannot borrow i18next. Every
//! language the panel offers has a row in each table here — the tests check
//! that none of them falls back to another language by accident.

/// The panel's languages. Anything unknown reads as English.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lang {
    Tr,
    En,
    De,
    Es,
    Ru,
}

impl Lang {
    pub(crate) fn of(locale: &str) -> Self {
        match locale.get(..2).unwrap_or("").to_ascii_lowercase().as_str() {
            "tr" => Lang::Tr,
            "de" => Lang::De,
            "es" => Lang::Es,
            "ru" => Lang::Ru,
            _ => Lang::En,
        }
    }

    /// A percentage as the language writes it: `%42` in Turkish, `42%` in
    /// English, `42 %` in German, Spanish and Russian.
    pub(crate) fn percent(self, value: impl std::fmt::Display) -> String {
        match self {
            Lang::Tr => format!("%{value}"),
            Lang::En => format!("{value}%"),
            Lang::De | Lang::Es | Lang::Ru => format!("{value}\u{a0}%"),
        }
    }

    /// A battery level, marked `~` when it is an estimate within a range.
    pub(crate) fn level(self, value: u8, approximate: bool) -> String {
        let level = self.percent(value);
        if approximate {
            format!("~{level}")
        } else {
            level
        }
    }

    pub(crate) fn system_battery(self) -> &'static str {
        match self {
            Lang::Tr => "Bu bilgisayarın pili",
            Lang::En => "This PC's battery",
            Lang::De => "Akku dieses PCs",
            Lang::Es => "Batería de este PC",
            Lang::Ru => "Батарея этого ПК",
        }
    }

    pub(crate) fn connected_title(self) -> &'static str {
        match self {
            Lang::Tr => "Cihaz bağlandı",
            Lang::En => "Device connected",
            Lang::De => "Gerät verbunden",
            Lang::Es => "Dispositivo conectado",
            Lang::Ru => "Устройство подключено",
        }
    }

    /// `level` comes from [`Lang::level`].
    pub(crate) fn low(self, product: &str, level: &str) -> (&'static str, String) {
        match self {
            Lang::Tr => ("Düşük pil", format!("{product} pil seviyesi {level} seviyesinde")),
            Lang::En => ("Low battery", format!("{product} battery is at {level}")),
            Lang::De => ("Akku schwach", format!("{product}: Akku bei {level}")),
            Lang::Es => ("Batería baja", format!("{product}: batería al {level}")),
            Lang::Ru => ("Низкий заряд", format!("{product}: заряд {level}")),
        }
    }

    pub(crate) fn full(self, product: &str) -> (&'static str, String) {
        match self {
            Lang::Tr => ("Şarj tamamlandı", format!("{product} tam dolu")),
            Lang::En => ("Charging complete", format!("{product} is fully charged")),
            Lang::De => ("Aufladen abgeschlossen", format!("{product} ist vollständig geladen")),
            Lang::Es => ("Carga completa", format!("{product} está completamente cargado")),
            Lang::Ru => ("Зарядка завершена", format!("{product}: заряжено полностью")),
        }
    }

    pub(crate) fn critical(self, product: &str, level: u8) -> (&'static str, String) {
        let level = self.percent(level);
        let title = match self {
            Lang::Tr => "Kritik pil",
            Lang::En => "Critical battery",
            Lang::De => "Akku kritisch",
            Lang::Es => "Batería crítica",
            Lang::Ru => "Критический заряд",
        };
        (title, format!("{product} {level}"))
    }

    pub(crate) fn eighty(self, product: &str) -> (String, String) {
        let eighty = self.percent(80);
        match self {
            Lang::Tr => (
                format!("{eighty} doldu"),
                format!("{product} {eighty}'e ulaştı. Pil ömrü için kabloyu şimdi çıkarabilirsin."),
            ),
            Lang::En => (
                format!("{eighty} charged"),
                format!("{product} reached {eighty}. Unplug now to spare the battery."),
            ),
            Lang::De => (
                format!("Zu {eighty} geladen"),
                format!("{product} hat {eighty} erreicht. Jetzt abstecken schont den Akku."),
            ),
            Lang::Es => (
                format!("Cargado al {eighty}"),
                format!("{product} ha llegado al {eighty}. Desconéctalo ahora para cuidar la batería."),
            ),
            Lang::Ru => (
                format!("Заряжено на {eighty}"),
                format!("{product}: заряд достиг {eighty}. Отключите кабель сейчас, чтобы батарея дольше прослужила."),
            ),
        }
    }

    /// A device that will not last the match that is starting. `rate` is the
    /// mouse's report rate in this game; `guessed` when it was not learned at it.
    pub(crate) fn before_match(
        self,
        game: &str,
        product: &str,
        rate: Option<u16>,
        minutes: u32,
        guessed: bool,
        match_minutes: u16,
    ) -> (String, String) {
        let at = rate.map(|hz| format!(" ({hz} Hz)")).unwrap_or_default();
        match self {
            Lang::Tr => (
                format!("{game}: pil maça yetmeyebilir"),
                format!(
                    "{product}{at} {}~{minutes} dk dayanır; bir maç ~{match_minutes} dk. Girmeden şarja tak.",
                    if guessed { "tahminen " } else { "" }
                ),
            ),
            Lang::En => (
                format!("{game}: battery may not last the match"),
                format!(
                    "{product}{at} lasts {}~{minutes} min; a match runs ~{match_minutes} min. Plug it in before you queue.",
                    if guessed { "an estimated " } else { "" }
                ),
            ),
            Lang::De => (
                format!("{game}: Akku reicht evtl. nicht"),
                format!(
                    "{product}{at} hält {}~{minutes} Min.; ein Match dauert ~{match_minutes} Min. Vorher anschließen.",
                    if guessed { "geschätzt " } else { "" }
                ),
            ),
            Lang::Es => (
                format!("{game}: la batería puede no durar"),
                format!(
                    "{product}{at} dura {}~{minutes} min; una partida dura ~{match_minutes} min. Conéctalo antes de entrar.",
                    if guessed { "aprox. " } else { "" }
                ),
            ),
            Lang::Ru => (
                format!("{game}: заряда может не хватить"),
                format!(
                    "{product}{at} продержится {}~{minutes} мин; матч длится ~{match_minutes} мин. Подключите заранее.",
                    if guessed { "примерно " } else { "" }
                ),
            ),
        }
    }

    /// `expected` is an estimate in points; the text says so.
    pub(crate) fn reminder(self, product: &str, level: u8, expected: u32) -> (&'static str, String) {
        let (level, expected) = (self.percent(level), self.percent(expected));
        match self {
            Lang::Tr => (
                "Şarj hatırlatıcısı",
                format!("{product} yarına yetmeyebilir: şu an {level}, yarın akşama kadar tahmini kullanım ≈ {expected}. Bu akşam şarj etmeyi düşün."),
            ),
            Lang::En => (
                "Charge reminder",
                format!("{product} may not last tomorrow: {level} now, estimated use until tomorrow evening ≈ {expected}. Consider charging it tonight."),
            ),
            Lang::De => (
                "Lade-Erinnerung",
                format!("{product} hält morgen vielleicht nicht durch: jetzt {level}, geschätzter Verbrauch bis morgen Abend ≈ {expected}. Am besten heute Abend laden."),
            ),
            Lang::Es => (
                "Recordatorio de carga",
                format!("Puede que {product} no aguante mañana: ahora {level}, uso estimado hasta mañana por la tarde ≈ {expected}. Plantéate cargarlo esta noche."),
            ),
            Lang::Ru => (
                "Напоминание о зарядке",
                format!("{product} может не хватить на завтра: сейчас {level}, ожидаемый расход до завтрашнего вечера ≈ {expected}. Стоит зарядить сегодня вечером."),
            ),
        }
    }

    /// Names the settings tab the way the panel does in each language.
    pub(crate) fn update(self, version: &str) -> (&'static str, String) {
        match self {
            Lang::Tr => ("Güncelleme var", format!("Battery Hub {version} hazır. Ayarlar > Genel'den kurabilirsin.")),
            Lang::En => ("Update available", format!("Battery Hub {version} is ready. Install it from Settings > General.")),
            Lang::De => (
                "Update verfügbar",
                format!("Battery Hub {version} ist bereit. Installiere es unter Einstellungen > Allgemein."),
            ),
            Lang::Es => (
                "Actualización disponible",
                format!("Battery Hub {version} está listo. Instálalo desde Ajustes > General."),
            ),
            Lang::Ru => (
                "Доступно обновление",
                format!("Battery Hub {version} готов. Установите его в разделе Настройки > Общие."),
            ),
        }
    }

    pub(crate) fn sound_test(self, full: bool) -> &'static str {
        match (self, full) {
            (Lang::Tr, true) => "Şarj tamamlandı — ses denemesi",
            (Lang::Tr, false) => "Düşük pil — ses denemesi",
            (Lang::En, true) => "Charging complete — sound test",
            (Lang::En, false) => "Low battery — sound test",
            (Lang::De, true) => "Aufladen abgeschlossen — Tontest",
            (Lang::De, false) => "Akku schwach — Tontest",
            (Lang::Es, true) => "Carga completa — prueba de sonido",
            (Lang::Es, false) => "Batería baja — prueba de sonido",
            (Lang::Ru, true) => "Зарядка завершена — проверка звука",
            (Lang::Ru, false) => "Низкий заряд — проверка звука",
        }
    }

    pub(crate) fn push_test(self) -> &'static str {
        match self {
            Lang::Tr => "Deneme bildirimi: telefon bildirimleri çalışıyor.",
            Lang::En => "Test notification: phone notifications work.",
            Lang::De => "Testbenachrichtigung: Handy-Benachrichtigungen funktionieren.",
            Lang::Es => "Notificación de prueba: las notificaciones al móvil funcionan.",
            Lang::Ru => "Тестовое уведомление: уведомления на телефон работают.",
        }
    }

    /// The Windows dialog before G HUB installs firmware.
    pub(crate) fn firmware_question(self, device: &str, current: &str, new: &str) -> String {
        match self {
            Lang::Tr => format!(
                "Bu cihazın firmware'i güncellensin mi?\n\n{device}\nYüklü sürüm: {current}\nYeni sürüm: {new}\n\n\
                 Yeni firmware'i cihaza G HUB yazar; alıcının da güncellemesi varsa ona da yazar. \
                 Bitene kadar cihazın ve alıcının bağlantısını kesme, cihazı ve bilgisayarı kapatma."
            ),
            Lang::En => format!(
                "Update the firmware of this device?\n\n{device}\nInstalled version: {current}\nNew version: {new}\n\n\
                 G HUB writes the new firmware to the device, and to its receiver if that has an update too. \
                 Until it finishes, keep the device and the receiver connected and do not switch off the device or the PC."
            ),
            Lang::De => format!(
                "Firmware dieses Geräts aktualisieren?\n\n{device}\nInstallierte Version: {current}\nNeue Version: {new}\n\n\
                 G HUB schreibt die neue Firmware auf das Gerät und auf den Empfänger, falls es auch für ihn ein Update gibt. \
                 Bis es fertig ist, Gerät und Empfänger verbunden lassen und weder Gerät noch PC ausschalten."
            ),
            Lang::Es => format!(
                "¿Actualizar el firmware de este dispositivo?\n\n{device}\nVersión instalada: {current}\nVersión nueva: {new}\n\n\
                 G HUB escribe el nuevo firmware en el dispositivo, y también en su receptor si tiene una actualización. \
                 Hasta que termine, no desconectes el dispositivo ni el receptor y no apagues el dispositivo ni el PC."
            ),
            Lang::Ru => format!(
                "Обновить прошивку этого устройства?\n\n{device}\nУстановленная версия: {current}\nНовая версия: {new}\n\n\
                 G HUB запишет новую прошивку в устройство, а также в приёмник, если для него есть обновление. \
                 До конца обновления не отключайте устройство и приёмник, не выключайте устройство и ПК."
            ),
        }
    }

    pub(crate) fn tooltip_lowest(self, lowest: u8) -> String {
        let lowest = self.percent(lowest);
        match self {
            Lang::Tr => format!("En düşük pil {lowest}"),
            Lang::En => format!("Lowest battery {lowest}"),
            Lang::De => format!("Niedrigster Akku {lowest}"),
            Lang::Es => format!("Batería más baja {lowest}"),
            Lang::Ru => format!("Минимальный заряд {lowest}"),
        }
    }

    pub(crate) fn tooltip_offline(self) -> &'static str {
        match self {
            Lang::Tr => "Battery Hub: cihaz yok",
            Lang::En => "Battery Hub: offline",
            Lang::De => "Battery Hub: offline",
            Lang::Es => "Battery Hub: sin conexión",
            Lang::Ru => "Battery Hub: нет устройств",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Lang; 5] = [Lang::Tr, Lang::En, Lang::De, Lang::Es, Lang::Ru];

    #[test]
    fn locales_map_to_their_language_and_unknown_ones_to_english() {
        assert_eq!(Lang::of("tr"), Lang::Tr);
        assert_eq!(Lang::of("de-DE"), Lang::De);
        assert_eq!(Lang::of("ES"), Lang::Es);
        assert_eq!(Lang::of("ru"), Lang::Ru);
        assert_eq!(Lang::of("fr"), Lang::En);
        assert_eq!(Lang::of(""), Lang::En);
        assert_eq!(Lang::of("ü"), Lang::En, "a short non-ASCII locale must not panic");
    }

    #[test]
    fn percentages_follow_each_language() {
        assert_eq!(Lang::Tr.level(42, false), "%42");
        assert_eq!(Lang::En.level(42, true), "~42%");
        assert_eq!(Lang::De.level(42, false), "42\u{a0}%");
        assert_eq!(Lang::En.low("Mouse", &Lang::En.level(84, true)).1, "Mouse battery is at ~84%");
    }

    #[test]
    fn every_language_has_its_own_text() {
        // A copy-paste slip would leave one language reading another's words.
        let texts: Vec<String> = ALL
            .iter()
            .map(|lang| {
                [
                    lang.connected_title().to_string(),
                    lang.low("X", "1").0.to_string(),
                    lang.full("X").1,
                    lang.critical("X", 3).0.to_string(),
                    lang.eighty("X").1,
                    lang.reminder("X", 10, 20).1,
                    lang.update("1.0").1,
                    lang.sound_test(true).to_string(),
                    lang.sound_test(false).to_string(),
                    lang.push_test().to_string(),
                    lang.tooltip_lowest(5),
                    lang.firmware_question("X", "1.0", "2.0").replace("\n\n", "\n"),
                ]
                .join("\n")
            })
            .collect();
        for (i, a) in texts.iter().enumerate() {
            for b in &texts[i + 1..] {
                assert_ne!(a, b);
            }
            for line in a.lines() {
                assert!(!line.trim().is_empty());
            }
        }
        // Each product name and number makes it into the sentence.
        for lang in ALL {
            assert!(lang.reminder("Kbd", 12, 30).1.contains("Kbd"));
            assert!(lang.reminder("Kbd", 12, 30).1.contains("12"));
            assert!(lang.reminder("Kbd", 12, 30).1.contains("30"));
            assert!(lang.update("9.9.9").1.contains("9.9.9"));
            let question = lang.firmware_question("Kbd", "4.1", "4.2");
            assert!(["Kbd", "4.1", "4.2", "G HUB"].iter().all(|part| question.contains(part)), "{question}");
        }
    }
}
