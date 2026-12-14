//! ru (default) / en strings for the `Tr` global in `ui/tr.slint`.
//!
//! The table and the Slint setters are generated from one list, so a key cannot exist
//! without its setter. `tests/i18n.rs` checks the list against `tr.slint`.

use crate::{MainWindow, Tr};
use slint::{ComponentHandle, SharedString};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Ru = 0,
    En = 1,
}

impl Lang {
    pub fn from_index(i: i32) -> Lang {
        if i == 1 {
            Lang::En
        } else {
            Lang::Ru
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub key: &'static str,
    pub ru: &'static str,
    pub en: &'static str,
}

type Setter = for<'a> fn(&Tr<'a>, SharedString);

macro_rules! strings {
    ($( $set:ident, $key:literal, $ru:literal, $en:literal; )*) => {
        static TABLE: &[Entry] = &[ $( Entry { key: $key, ru: $ru, en: $en } ),* ];
        static SETTERS: &[Setter] = &[ $( |t, v| t.$set(v) ),* ];
    };
}

strings! {
    set_nav_home, "nav-home", "Главная", "Home";
    set_nav_sources, "nav-sources", "Источники", "Sources";
    set_nav_settings, "nav-settings", "Настройки", "Settings";
    set_nav_about, "nav-about", "О программе", "About";

    set_state_idle, "state-idle", "Не выбрано", "Nothing selected";
    set_state_ready, "state-ready", "Готово", "Ready";
    set_state_live, "state-live", "Идёт показ", "Live";
    set_state_paused, "state-paused", "Пауза", "Paused";
    set_state_lost, "state-lost", "Окно потеряно", "Window lost";
    set_state_grabbing, "state-grabbing", "Получаем кадр…", "Grabbing a frame…";
    set_source_none, "source-none", "Окно не выбрано", "No window selected";

    set_home_title, "home-title", "Together", "Together";
    set_home_subtitle, "home-subtitle", "Плитки участников звонка как отдельные карточки на рабочем столе.", "Call participant tiles as separate cards on your desktop.";
    set_home_step_1, "home-step-1", "Откройте звонок и выберите его окно на странице «Источники».", "Open your call and pick its window on the Sources page.";
    set_home_step_2, "home-step-2", "Обведите мышью плитки участников на снимке окна.", "Drag a rectangle around each participant tile on the snapshot.";
    set_home_step_3, "home-step-3", "Нажмите «Показать карточки» и расставьте их где удобно.", "Press Show cards and arrange them wherever you like.";
    set_go_sources, "go-sources", "Выбрать окно", "Choose window";
    set_cards_title, "cards-title", "Карточки", "Cards";
    set_cards_none, "cards-none", "Карточки не показаны", "Cards are hidden";
    set_cards_count, "cards-count", "Карточек", "Cards";
    set_show_cards, "show-cards", "Показать карточки", "Show cards";
    set_hide_cards, "hide-cards", "Скрыть карточки", "Hide cards";
    set_click_through_title, "click-through-title", "Сквозные клики", "Click-through";
    set_click_through_desc, "click-through-desc", "Клики проходят сквозь карточки в окна под ними.", "Clicks pass through the cards to the windows below.";
    set_click_through_warn_title, "click-through-warn-title", "Карточки не принимают клики", "Cards ignore the mouse";
    set_click_through_warn_body, "click-through-warn-body", "Чтобы вернуть управление, нажмите {hotkey} или выключите переключатель.", "To get control back press {hotkey} or switch this off.";
    set_paused_title, "paused-title", "Показ на паузе", "Capture is paused";
    set_paused_body, "paused-body", "Окно свёрнуто или не отдаёт кадры. Разверните его, и карточки оживут.", "The window is minimized or sends no frames. Restore it and the cards resume.";
    set_lost_title, "lost-title", "Окно закрыто", "Window closed";
    set_lost_body, "lost-body", "Выберите окно звонка заново на странице «Источники».", "Pick the call window again on the Sources page.";

    set_sources_title, "sources-title", "Источники", "Sources";
    set_sources_subtitle, "sources-subtitle", "Выберите окно звонка и отметьте участников.", "Pick the call window and mark the participants.";
    set_windows_header, "windows-header", "Окна", "Windows";
    set_refresh_list, "refresh-list", "Обновить список", "Refresh list";
    set_no_windows, "no-windows", "Подходящих окон нет", "No suitable windows";
    set_kind_discord, "kind-discord", "Discord", "Discord";
    set_kind_telegram, "kind-telegram", "Telegram", "Telegram";
    set_kind_browser, "kind-browser", "Браузер", "Browser";
    set_kind_other, "kind-other", "Другое", "Other";
    set_regions_header, "regions-header", "Участники", "Participants";
    set_regions_hint, "regions-hint", "Обведите плитку участника мышью. Можно до 8 областей.", "Drag around a participant tile. Up to 8 regions.";
    set_preview_empty, "preview-empty", "Выберите окно слева, и здесь появится его снимок.", "Pick a window on the left to see its snapshot here.";
    set_refresh_still, "refresh-still", "Обновить снимок", "Refresh snapshot";
    set_remove_region, "remove-region", "Удалить область", "Remove region";
    set_participant, "participant", "Участник", "Participant";
    set_privacy_note, "privacy-note", "Снимок хранится только в памяти и не сохраняется на диск.", "The snapshot stays in memory and is never saved to disk.";

    set_notice_grab_failed, "notice-grab-failed", "Не удалось получить кадр окна. Проверьте, что оно не свёрнуто, и обновите снимок.", "Could not get a frame from the window. Make sure it is not minimized and refresh the snapshot.";
    set_notice_minimized, "notice-minimized", "Окно свёрнуто, показ на паузе.", "The window is minimized, capture is paused.";
    set_notice_start_failed, "notice-start-failed", "Не удалось начать захват окна.", "Could not start capturing the window.";
    set_notice_need_region, "notice-need-region", "Сначала отметьте хотя бы одного участника.", "Mark at least one participant first.";
    set_notice_need_source, "notice-need-source", "Сначала выберите окно.", "Pick a window first.";
    set_notice_overlay_failed, "notice-overlay-failed", "Не удалось создать карточки.", "Could not create the cards.";
    set_notice_window_gone, "notice-window-gone", "Окно закрыто или недоступно. Карточки скрыты.", "The window was closed or is unavailable. Cards are hidden.";
    set_notice_hotkey_failed, "notice-hotkey-failed", "Не удалось зарегистрировать глобальное сочетание клавиш для выхода из сквозных кликов, поэтому они недоступны. Возможно, оно занято другим приложением.", "Could not register the global shortcut that leaves click-through, so click-through is unavailable. Another app may be using it.";
    set_close_notice, "close-notice", "Закрыть", "Dismiss";
    set_notice_title, "notice-title", "Внимание", "Heads up";

    set_settings_title, "settings-title", "Настройки", "Settings";
    set_settings_subtitle, "settings-subtitle", "Язык, тема и анимации.", "Language, theme and motion.";
    set_language, "language", "Язык", "Language";
    set_language_desc, "language-desc", "Язык интерфейса.", "Interface language.";
    set_lang_ru, "lang-ru", "Русский", "Русский";
    set_lang_en, "lang-en", "English", "English";
    set_theme, "theme", "Тема", "Theme";
    set_theme_desc, "theme-desc", "Системная тема читается при запуске и при выборе.", "The system theme is read at start and when selected.";
    set_theme_system, "theme-system", "Системная", "System";
    set_theme_dark, "theme-dark", "Тёмная", "Dark";
    set_theme_light, "theme-light", "Светлая", "Light";
    set_reduce_motion, "reduce-motion", "Меньше анимации", "Reduce motion";
    set_reduce_motion_desc, "reduce-motion-desc", "Отключает плавные переходы в окне управления.", "Turns off smooth transitions in this window.";

    set_about_title, "about-title", "О программе", "About";
    set_about_version, "about-version", "Версия", "Version";
    set_about_tagline, "about-tagline", "Together обеспечивает пользовательский опыт.", "Together provides the user experience.";
    set_about_licenses, "about-licenses", "Лицензии", "Licenses";
    set_about_slint, "about-slint", "Slint, Royalty-free 2.0", "Slint, Royalty-free 2.0";
    set_about_privacy_title, "about-privacy-title", "Приватность", "Privacy";
    set_about_privacy_body, "about-privacy-body", "Together захватывает только выбранное вами окно, ничего не отправляет в сеть и не записывает кадры на диск. Доступ к микрофону и камере не нужен.", "Together captures only the window you pick, sends nothing over the network and never writes frames to disk. It does not need microphone or camera access.";
}

/// All keys with both translations.
pub fn table() -> &'static [Entry] {
    TABLE
}

/// Fills the `Tr` global of `ui` with the strings of `lang` (no hotkey known).
pub fn apply(ui: &MainWindow, lang: Lang) {
    apply_with_hotkey(ui, lang, None);
}

/// Like [`apply`], and fills the `{hotkey}` placeholder from the registered combination.
pub fn apply_with_hotkey(ui: &MainWindow, lang: Lang, hotkey: Option<&str>) {
    let tr = ui.global::<Tr>();
    let hk = hotkey.unwrap_or("-");
    for (e, set) in TABLE.iter().zip(SETTERS) {
        let text = match lang {
            Lang::Ru => e.ru,
            Lang::En => e.en,
        };
        set(&tr, SharedString::from(text.replace("{hotkey}", hk)));
    }
}
