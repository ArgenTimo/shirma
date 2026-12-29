//! Localisation: everything the core and the window backend say to the user, and the names of saved files.
//! The rest of the window is in `crates/shirma-app/ui/texts.js`, the installer in `packaging/ru.isl`.

use crate::lang::Lang;

pub const NO_MODEL: &str =
    "Не получилось запустить помощника внутри программы. Перезагрузите компьютер и попробуйте ещё раз.";
pub const NOT_WORD: &str = "Этот файл не открывается как документ Word. Откройте его в Word, сохраните как «Документ Word (.docx)» и выберите снова.";
pub const NOT_SAVED: &str = "Не получилось сохранить файл. Проверьте, есть ли место на диске, и попробуйте ещё раз.";
pub const GONE: &str = "Этот документ не нашёлся. Вернитесь в начало и откройте его заново.";
pub const NO_MEMORY: &str = "Не хватает памяти. Закройте другие программы и попробуйте ещё раз.";
pub const LOCKED: &str = "Файл не открывается. Если он открыт в Word, закройте его и попробуйте ещё раз.";
pub const EMPTY_PASTE: &str = "Вставьте сюда текст перевода.";
pub const UNKNOWN_COMMAND: &str = "Неизвестная команда.";
pub const BUSY: &str = "Подождите, программа ещё занята предыдущим документом.";
pub const UNCHECKED_LEFT: &str =
    "Есть страницы, которые программа не смогла проверить. Прочитайте их и нажмите «Прочитано, всё в порядке».";
pub const DOUBTS_LEFT: &str = "Сначала ответьте, что делать с отмеченными местами: скрыть или оставить.";
pub const MASKED_NAME: &str = "Документ для перевода";
pub const EMPTY_FIELD: &str = "Это поле нельзя оставить пустым.";
pub const PICK_AGAIN: &str = "Выберите файл с переводом ещё раз.";
pub const CRASHED: &str =
    "С этим документом программа не справилась. Он не изменён. Попробуйте сохранить его в Word заново.";
pub const NO_TEXT: &str =
    "В этом документе нет текста. Возможно, внутри только картинка. Сохраните документ как PDF и откройте его.";
pub const PDF_PASSWORD: &str = "Этот PDF закрыт паролем. Откройте его, сохраните без пароля и выберите снова.";
pub const PDF_TOO_LARGE: &str = "Этот PDF слишком большой. Разделите его на части и откройте их по одной.";
pub const PDF_BROKEN: &str = "Этот файл не открывается как PDF. Возможно, он повреждён.";
pub const PDF_NO_LIBRARY: &str = "В программе не хватает файла для чтения PDF. Установите «Ширму» заново.";
pub const BLURRED: &str = "На этом скане почти ничего не разобрать. Отсканируйте документ ещё раз, крупнее и ровнее.";
pub const STRANGER: &str = "Этот перевод не похож ни на один из ваших документов. Проверьте, тот ли файл вы выбрали.";
pub const REVIEW_CHANGED: &str =
    "Пока программа работала, отметки в документе изменились. Сохраните его и переведите заново.";
/// Stands in the document where the page had a picture.
pub const PICTURE: &str = "[изображение]";
pub const VAULT_IO: &str = "не получилось прочитать или записать файл";
pub const VAULT_UNREADABLE: &str = "файл повреждён или создан на другом компьютере";
pub const APP: &str = "Ширма";
pub const OPEN_FILTER: &str = "Word и PDF";
pub const UPDATE_NETWORK: &str = "Не получилось связаться с сайтом обновлений. Проверьте интернет и попробуйте ещё раз. Программой можно пользоваться дальше.";
pub const UPDATE_UNTRUSTED: &str =
    "Обновление не прошло проверку, поэтому не установлено. Программой можно пользоваться дальше.";
pub const UPDATE_DISK: &str = "Не получилось сохранить обновление. Проверьте, есть ли место на диске.";
pub const UPDATE_WINDOWS_ONLY: &str = "Кнопка обновления работает только в Windows.";
pub const UPDATE_AGAIN: &str = "Нажмите «Обновить» ещё раз.";
pub const UPDATE_NOT_STARTED: &str = "Не получилось запустить установку обновления. Попробуйте ещё раз.";
pub const FILE_GONE: &str = "Файл не нашёлся. Возможно, его переместили или удалили.";
pub const FOLDER_NOT_OPENED: &str = "Не получилось открыть папку.";
pub const FILE_NOT_OPENED: &str = "Не получилось открыть файл в Word.";
pub const INCOMPLETE: &str =
    "Программа установлена не полностью. Запустите установочный файл ещё раз: ваши документы сохранятся.";

pub fn no_folder(reason: &str) -> String {
    format!("Не получилось открыть папку программы: {reason}.")
}

pub fn translated_name(base: &str) -> String {
    format!("{base} — перевод")
}

/// Pages that could not be read, by number.
pub fn unreadable_pages(pages: &[String]) -> String {
    let shown = if pages.len() > 12 { format!("{} и другие", pages[..12].join(", ")) } else { pages.join(", ") };
    format!("Эти страницы не получилось прочитать: {shown}. Установите «Ширму» заново или попробуйте другой скан.")
}

/// The request for ChatGPT or Claude. The better it keeps the structure, the better the layout comes back.
pub fn request(to: &str) -> String {
    let language = match Lang::from_code(to) {
        Some(Lang::Be) => "белорусский",
        Some(Lang::Ru) => "русский",
        Some(Lang::Uk) => "украинский",
        Some(Lang::En) => "английский",
        _ => "итальянский",
    };
    format!(
        "Переведи приложенный документ Word на {language} язык. Это юридический документ, перевод должен быть точным и полным.\n\n\
         Верни готовый файл .docx. Не создавай документ заново: открой мой файл и замени в нём текст переводом, абзац за абзацем.\n\
         — Сохрани все абзацы и таблицы в том же порядке. Не объединяй, не разделяй и не пропускай их.\n\
         — Не добавляй заголовков, примечаний и пояснений.\n\
         — Имена, названия, номера, даты и суммы перенеси точно. Не исправляй их, даже если они кажутся странными или итог не сходится.\n\
         — Имена и названия пиши одинаково во всём документе."
    )
}
