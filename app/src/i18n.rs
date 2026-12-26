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
    set_idle, "idle", "Вы и друзья поверх любых окон", "You and your friends on top of any window";
    set_idle_hint, "idle-hint", "Покажите себя прямо с камеры или найдите звонок в Discord. Дальше Together ждёт звонка сам, отключить можно в настройках.", "Show yourself straight from your camera, or find the call in Discord. From then on Together waits for calls by itself; you can turn that off in the settings.";
    set_looking, "looking", "Ищу звонок", "Looking for the call";
    set_looking_hint, "looking-hint", "Обычно хватает пары секунд.", "It usually takes a couple of seconds.";
    set_no_call, "no-call", "Жду звонок", "Waiting for a call";
    set_no_call_hint, "no-call-hint", "Откройте Discord, дальше всё само.", "Open Discord, the rest is automatic.";
    set_no_cameras, "no-cameras", "Камер пока не видно", "No cameras yet";
    set_no_cameras_hint, "no-cameras-hint", "Программа ищет лица. Включите камеру и немного света. Не помогло? Обведите камеру сами.", "Together looks for faces. Turn on a camera and some light. No luck? Mark the camera yourself.";
    set_minimized, "minimized", "Окно звонка свёрнуто", "The call window is minimized";
    set_minimized_hint, "minimized-hint", "Разверните его: свёрнутое окно не отдаёт видео.", "Restore it: a minimized window gives no video.";
    set_frozen, "frozen", "Видео остановилось", "The video stopped";
    set_frozen_hint, "frozen-hint", "Discord закрыт другими окнами и не показывает видео. Оставьте на виду хотя бы его край.", "Discord is behind other windows and shows no video. Keep at least an edge of it visible.";
    set_wake_title, "wake-title", "Перезапустим Discord один раз", "Restart Discord once";
    set_wake_text, "wake-text", "Когда фильм или игра закрывают Discord, он перестаёт показывать видео, и карточки замирают. Together запустит его так, чтобы этого не было.", "When a film or a game covers Discord, it stops its video and the cards freeze. Together will start it so that this does not happen.";
    set_wake_call, "wake-call", "Если вы сейчас в звонке, он прервётся: в него нужно будет вернуться. Дальше Together делает это сам, сразу после запуска Discord.", "If you are in a call, it ends and you will have to join it again. From then on Together does this by itself, right after Discord starts.";
    set_wake_now, "wake-now", "Перезапустить Discord", "Restart Discord";
    set_wake_later, "wake-later", "Не сейчас", "Not now";
    set_wake_notice, "wake-notice", "Под фильмом на весь экран видео замрёт.", "Under a full screen film the video will freeze.";
    set_wake_fix, "wake-fix", "Исправить", "Fix";
    set_failed, "failed", "Не получилось вывести картинку", "The picture could not be shown";
    set_failed_hint, "failed-hint", "Пробую ещё раз. Если не пройдёт, обновите драйвер видеокарты.", "Trying again. If it keeps failing, update the graphics driver.";
    set_live, "live", "Камеры на экране", "Cameras are on screen";
    set_show, "show", "Найти звонок", "Find the call";
    set_cancel, "cancel", "Отмена", "Cancel";
    set_hide, "hide", "Убрать с экрана", "Take off the screen";
    set_settings, "settings", "Настройки", "Settings";
    set_back, "back", "Назад", "Back";
    set_you, "you", "Вы", "You";
    set_person, "person", "Участник", "Participant";
    set_everyone, "everyone", "Всем", "Everyone";
    set_shape, "shape", "Форма", "Shape";
    set_frame, "frame", "Украшение", "Decoration";
    set_mask, "mask", "Маска", "Mask";
    set_size, "size", "Размер", "Size";
    set_place, "place", "Расставить", "Arrange";
    set_none, "none", "Без украшений", "None";
    set_shape_soft, "shape-soft", "Скруглённая", "Rounded";
    set_shape_circle, "shape-circle", "Круг", "Circle";
    set_shape_heart, "shape-heart", "Сердце", "Heart";
    set_shape_straight, "shape-straight", "Прямая", "Straight";
    set_frame_bow, "frame-bow", "Бант", "Bow";
    set_frame_cherry, "frame-cherry", "Вишня", "Cherry";
    set_frame_hearts, "frame-hearts", "Сердечки", "Hearts";
    set_frame_night, "frame-night", "Луна и звёзды", "Moon and stars";
    set_frame_cat, "frame-cat", "Кошачьи уши", "Cat ears";
    set_mask_cat, "mask-cat", "Котик", "Cat";
    set_mask_bunny, "mask-bunny", "Зайчик", "Bunny";
    set_mask_glasses, "mask-glasses", "Очки", "Glasses";
    set_mask_stache, "mask-stache", "Усы", "Moustache";
    set_mask_crown, "mask-crown", "Корона", "Crown";
    set_place_corners, "place-corners", "По углам", "In the corners";
    set_place_right, "place-right", "Справа", "On the right";
    set_place_left, "place-left", "Слева", "On the left";
    set_place_top, "place-top", "Сверху", "At the top";
    set_clicks, "clicks", "Пропускать клики", "Let clicks through";
    set_clicks_hint, "clicks-hint", "Карточки не мешают мыши. Включить и выключить: {hotkey}", "Cards do not catch the mouse. Turn on and off: {hotkey}";
    set_clicks_no_key, "clicks-no-key", "Сочетание для выхода занято другой программой.", "Another program uses the hotkey to leave this mode.";
    set_auto, "auto", "Показывать автоматически", "Show cameras automatically";
    set_auto_hint, "auto-hint", "Как только начнётся звонок.", "As soon as a call starts.";
    set_autostart, "autostart", "Запускать вместе с Windows", "Start with Windows";
    set_alive, "alive", "Не давать Discord заснуть", "Keep Discord awake";
    set_alive_hint, "alive-hint", "Together запускает его так, чтобы видео не останавливалось под фильмом или игрой.", "Together starts it so that its video goes on under a film or a game.";
    set_own, "own", "Своя камера", "Own camera";
    set_own_hint, "own-hint", "Маску увидят все в звонке, а ваша карточка не остановится.", "Everyone in the call sees your mask, and your card never stops.";
    set_own_now, "own-now", "Показать мою камеру", "Show my camera";
    set_own_short, "own-short", "Моя камера", "My camera";
    set_own_wait_hint, "own-wait-hint", "Вы появитесь на экране, как только в звонке включится камера Together. Или нажмите кнопку.", "You appear on the screen as soon as the call uses the camera Together. Or press the button.";
    set_friend, "friend", "Друг", "Friend";
    set_friend_hint, "friend-hint", "Видеть друг друга напрямую, без окна Discord.", "See each other directly, without the window of Discord.";
    set_friend_open, "friend-open", "Открыть", "Open";
    set_friend_invite, "friend-invite", "Позвать друга", "Invite a friend";
    set_friend_text, "friend-text", "Ваши камеры идут друг другу напрямую. Окно Discord не нужно, его можно свернуть. Голос остаётся в Discord.", "Your cameras go to each other directly. The window of Discord is not needed, you can minimize it. The voice stays in Discord.";
    set_friend_steps, "friend-steps", "Нажмите кнопку и вставьте файл в чат с другом. Он откроет файл и нажмёт «Соединиться». Это нужно один раз.", "Press the button and paste the file into the chat with your friend. They open it and press Connect. Once is enough.";
    set_friend_private, "friend-private", "Видео зашифровано и идёт прямо на компьютер друга. Если сеть этого не позволяет, оно проходит через общий сервер, который его не видит.", "The video is encrypted and goes straight to the computer of your friend. If the network does not allow that, it passes a public server that cannot see it.";
    set_friend_by_server, "friend-by-server", "Соединиться напрямую не получилось, видео идёт через общий сервер, поэтому картинка проще. Поможет другая сеть или UPnP, включённый в роутере.", "There is no direct way, so the video goes through a public server and is simpler. Another network helps, or UPnP turned on in the router.";
    set_friend_copy, "friend-copy", "Копировать текстом", "Copy as text";
    set_friend_paste, "friend-paste", "Вставить текст", "Paste a text";
    set_friend_invite_camera, "friend-invite-camera", "Позвать друга и включить камеру", "Invite a friend and start my camera";
    set_friend_file, "friend-file", "Файл для друга скопирован. Нажмите Ctrl+V в чате с ним. Для Discord файл велик, подойдёт Telegram. Дальше соединитесь сами.", "The file for your friend is copied. Press Ctrl+V in your chat. It is too large for Discord, Telegram works. The rest happens by itself.";
    set_friend_not_there, "friend-not-there", "Друг пока не в сети. Together соединится сам, когда он откроет программу.", "Your friend is not there yet. Together connects by itself once they open the program.";
    set_guest, "guest", "Друг зовёт вас", "Your friend invites you";
    set_guest_text, "guest-text", "Вы увидите друг друга поверх любых окон: фильма, игры, браузера. Голос остаётся в Discord.", "You will see each other on top of everything: a film, a game, the browser. The voice stays in Discord.";
    set_guest_yes, "guest-yes", "Соединиться и включить камеру", "Connect and start my camera";
    set_guest_no, "guest-no", "Не сейчас", "Not now";
    set_friend_copied, "friend-copied", "Приглашение скопировано. Отправьте его другу: он скопирует этот текст и нажмёт в Together «Вставить текст».", "The invitation is copied. Send it to your friend: they copy that text and press Paste a text in Together.";
    set_friend_not_copied, "friend-not-copied", "Скопировать не получилось. Попробуйте ещё раз.", "It could not be copied. Please try again.";
    set_friend_no_code, "friend-no-code", "Сначала скопируйте сообщение с приглашением, потом нажмите «Вставить текст».", "Copy the message with the invitation first, then press Paste a text.";
    set_friend_joining, "friend-joining", "Соединяюсь, это может занять полминуты.", "Connecting, this may take half a minute.";
    set_friend_not_met, "friend-not-met", "Это приглашение уже использовано или отменено. Попросите у друга новое.", "This invitation was used already or taken back. Ask your friend for a new one.";
    set_friend_is_up, "friend-is-up", "Друг на связи", "Your friend is connected";
    set_friend_away, "friend-away", "Жду друга", "Waiting for your friend";
    set_friend_known_text, "friend-known-text", "Соединение включается само, когда Together открыт у обоих. Друг появится на экране, как только покажет свою камеру.", "You are connected whenever Together is open on both sides. Your friend appears as soon as they show their camera.";
    set_friend_forget, "friend-forget", "Забыть друга", "Forget this friend";
    set_own_title, "own-title", "Своя камера", "Own camera";
    set_own_text, "own-text", "Together сам берёт вашу камеру и рисует маску. Кнопка «Показать мою камеру» сразу выводит вас на экран, Discord для этого не нужен.", "Together uses your camera itself and draws the mask. \"Show my camera\" puts you on the screen at once, without Discord.";
    set_own_step, "own-step", "Чтобы маску видели в звонке, выберите в Discord камеру Together: Настройки, Голос и видео, Камера. Нет в списке? Перезапустите Discord.", "To show the mask in the call, choose the camera Together in Discord: Settings, Voice & Video, Camera. Not in the list? Restart Discord.";
    set_own_private, "own-private", "Камера работает, пока вы на экране или вас смотрит звонок. Видео не сохраняется. Пока в Discord выбрана камера Together, программа должна быть запущена.", "The camera only runs while you are on the screen or the call watches you. Nothing is saved. While Discord uses the camera Together, this program has to run.";
    set_own_which, "own-which", "Какую камеру взять", "Which camera to use";
    set_own_on, "own-on", "Включить", "Turn on";
    set_own_off, "own-off", "Выключить", "Turn off";
    set_own_failed, "own-failed", "Камера «Together» не добавилась. Попробуйте ещё раз.", "The camera Together could not be added. Please try again.";
    set_own_missing, "own-missing", "Камера не найдена. Подключите её.", "No camera found. Please connect it.";
    set_own_denied, "own-denied", "Windows не даёт доступ к камере. Разрешите его: Параметры, Конфиденциальность, Камера.", "Windows blocks the camera. Allow it: Settings, Privacy, Camera.";
    set_own_busy, "own-busy", "Вашу камеру держит Discord или другая программа. Выберите в Discord камеру Together: Настройки, Голос и видео, Камера.", "Discord or another program holds your camera. Choose the camera Together in Discord: Settings, Voice & Video, Camera.";
    set_taken, "taken", "Игра во весь экран может закрывать карточки. Если их не видно, выберите в настройках игры режим «Без рамки».", "A full-screen game can hide the cards. If you do not see them, choose the borderless mode in the settings of the game.";
    set_taken_more, "taken-more", "Нет такого режима, а видеокарта NVIDIA? В панели NVIDIA для «Метода отображения Vulkan/OpenGL» выберите слой поверх DXGI.", "No such mode, and a graphics card by NVIDIA? In the NVIDIA Control Panel set the Vulkan/OpenGL present method to layered on DXGI.";
    set_taken_ok, "taken-ok", "Понятно", "Got it";
    set_own_gone, "own-gone", "Камера перестала отвечать. Пробую снова.", "The camera stopped answering. Trying again.";
    set_subtitles, "subtitles", "Не закрывать субтитры", "Keep subtitles clear";
    set_subtitles_hint, "subtitles-hint", "Карточки не заходят в низ экрана.", "Cards stay out of the bottom of the screen.";
    set_private, "private", "Скрыть на демонстрации экрана", "Hide from screen sharing";
    set_private_hint, "private-hint", "Карточки не попадут в трансляцию и запись.", "Cards stay out of streams and recordings.";
    set_smooth, "smooth", "Плавность", "Smoothness";
    set_smooth_eco, "smooth-eco", "15 к/с", "15 fps";
    set_smooth_normal, "smooth-normal", "30 к/с", "30 fps";
    set_smooth_high, "smooth-high", "60 к/с", "60 fps";
    set_theme, "theme", "Тема", "Theme";
    set_theme_system, "theme-system", "Системная", "System";
    set_theme_light, "theme-light", "Светлая", "Light";
    set_theme_dark, "theme-dark", "Тёмная", "Dark";
    set_language, "language", "Язык", "Language";
    set_language_system, "language-system", "Системный", "System";
    set_language_ru, "language-ru", "Русский", "Русский";
    set_language_en, "language-en", "English", "English";
    set_source, "source", "Другое окно звонка", "Another call window";
    set_source_hint, "source-hint", "Например, браузер.", "A browser, for example.";
    set_source_pick, "source-pick", "Выбрать", "Choose";
    set_source_title, "source-title", "Где идёт звонок?", "Where is the call?";
    set_source_empty, "source-empty", "Подходящих окон нет. Откройте звонок и вернитесь сюда.", "No suitable windows. Open the call and come back.";
    set_browser, "browser", "Браузер", "Browser";
    set_marks, "marks", "Камеры нашлись неверно", "Wrong cameras found";
    set_marks_hint, "marks-hint", "Обведите их на снимке звонка.", "Mark them on a picture of the call.";
    set_mark, "mark", "Обвести", "Mark";
    set_mark_auto, "mark-auto", "Искать автоматически", "Find automatically";
    set_mark_title, "mark-title", "Обведите камеры", "Mark the cameras";
    set_mark_hint, "mark-hint", "Проведите мышью по каждой. Лишнюю нажмите, чтобы убрать.", "Drag over each one. Click a mark to remove it.";
    set_mark_empty, "mark-empty", "Снимка нет. Откройте окно звонка и попробуйте ещё раз.", "No picture. Open the call window and try again.";
    set_done, "done", "Готово", "Done";
    set_about, "about", "Видео нигде не сохраняется. Ваша камера включается, только если вы разрешили «Свою камеру», и видна только звонку, где выбрана камера Together, и вашему другу. Микрофон не нужен.", "Video is never saved. Your camera is only used if you allowed your own camera, and only seen by the call that uses the camera Together and by your friend. The microphone is never used.";
    set_licences, "licences", "Шрифт Onest (OFL 1.1), значки Lucide (ISC), поиск лиц YuNet (BSD-3-Clause, © 2015-2019 Shiqi Yu), точки лица MediaPipe (Apache 2.0).", "Onest font (OFL 1.1), Lucide icons (ISC), YuNet face detection (BSD-3-Clause, © 2015-2019 Shiqi Yu), MediaPipe face points (Apache 2.0).";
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

/// One string by key, for text outside the window (tray) and for model labels.
pub fn text(lang: Lang, key: &str) -> &'static str {
    TABLE
        .iter()
        .find(|e| e.key == key)
        .map_or("", |e| match lang {
            Lang::Ru => e.ru,
            Lang::En => e.en,
        })
}
