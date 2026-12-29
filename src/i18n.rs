use std::env;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    En,
    Ru,
}

pub struct Tables {
    pub keys: &'static [&'static str],
    pub months: [&'static str; 12],
    pub months_genitive: [&'static str; 12],
    pub weekdays: [&'static str; 7],
}

macro_rules! define_keys {
    ($($variant:ident => $en:expr, $ru:expr;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Key {
            $($variant),+
        }

        #[allow(dead_code)]
        pub const ALL_KEYS: &[Key] = &[$(Key::$variant),+];

        static EN: Tables = Tables {
            keys: &[$($en),+],
            months: [
                "January", "February", "March", "April", "May", "June",
                "July", "August", "September", "October", "November", "December",
            ],
            months_genitive: [
                "January", "February", "March", "April", "May", "June",
                "July", "August", "September", "October", "November", "December",
            ],
            weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        };

        static RU: Tables = Tables {
            keys: &[$($ru),+],
            months: [
                "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
                "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
            ],
            months_genitive: [
                "января", "февраля", "марта", "апреля", "мая", "июня",
                "июля", "августа", "сентября", "октября", "ноября", "декабря",
            ],
            weekdays: ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"],
        };
    };
}

define_keys! {
    EmptyEvents => "No events", "Нет событий";
    TodayLine => "today                  {} {} {}          events: {}", "сегодня                {} {} {}        событий: {}";
    EventsHeader => " Events", " События";
    NoteTitle => "Note", "Заметка";
    NotifyLabel => "Notify", "Напоминание";
    HintCalendar => "q Quit Tab Events a Add ^G Today hjkl Move s Sync", "q Выход Tab События a Добавить ^G Сегодня hjkl Ход s Синх.";
    HintEvents => "q Quit Tab Cal. a Add e Edit d Del n Note ! Notify v View Space Mark i Imp. x Exp. s Sync ↑↓", "q Выход Tab Кал. a Доб. e Изм. d Удал. n Зам. ! Напомн. v Вид Space Метка i Имп. x Эксп. s Синх. ↑↓";
    CloseHint => "Esc/q Close", "Esc/q Закрыть";
    TerminalTooSmall => "Terminal is too small: minimum {}x{}. Esc/q to quit.", "Терминал слишком мал: нужно минимум {}x{}. Esc/q — выход.";
    NextAppointment => "next appointment:\n", "Следующее мероприятие:\n";

    PromptAddStart => "Enter start time ([hh:mm] or [hhmm]), leave blank for an all-day event:", "Введите время начала ([чч:мм] или [ччмм]), оставьте пустым для события на весь день:";
    PromptAddEnd => "Enter end time as date (and/or time) or duration ('?' for input formats):", "Введите время окончания как дату (и/или время) или длительность ('?' — форматы ввода):";
    PromptAddEndHelp => "Time: hh:mm (hh: or :mm) or hhmm. Duration: +mm, +hh:mm, +??d??h??m.", "Время: чч:мм (чч: или :мм) или ччмм. Длительность: +мм, +чч:мм, +??д??ч??м.";
    PromptEnterDescription => "Enter description:", "Введите описание:";
    PromptEditSummary => "Enter the new item description:", "Введите новое описание события:";
    PromptEditStart => "Enter start date [YYYY-MM-DD] and/or time ([hh:mm] or [hhmm]):", "Введите дату [ГГГГ-ММ-ДД] и/или время ([чч:мм] или [ччмм]):";
    PromptEditEnd => "Enter end date (and/or time) or duration ('?' for input formats):", "Введите дату окончания (и/или время) или длительность ('?' — форматы ввода):";
    PromptEditEndHelp => "Date: YYYY-MM-DD (and/or time), year or month may be omitted. Time: hh:mm (hh: or :mm) or hhmm. Duration: +mm, +hh:mm, +??d??h??m.", "Дата: ГГГГ-ММ-ДД (и/или время), год или месяц можно опустить. Время: чч:мм (чч: или :мм) или ччмм. Длительность: +мм, +чч:мм, +??д??ч??м.";
    PromptNotify => "Notify before (e.g. 1h2m)", "Напомнить за (например, 1h2m)";
    PromptImportPath => "Import from ICS (file path):", "Импорт из ICS (путь к файлу):";
    PromptExportOne => "Export to ICS (file path):", "Экспорт в ICS (путь к файлу):";
    PromptExportMarked => "Export marked events to ICS (file path):", "Экспорт отмеченных в ICS (путь к файлу):";
    PromptExportAll => "Export all events to ICS (file path):", "Экспорт всех в ICS (путь к файлу):";

    ChoiceEdit => "Edit: (1) Start time, (2) End time, (3) Description, (4) Move?", "Изменить: (1) Начало, (2) Окончание, (3) Описание, (4) Перенести?";
    ChoiceDeleteRecurring => "This item is recurrent. Delete (s)elected occurrence or (a)ll occurrences?", "Повторяющееся событие. Удалить (s) выбранное вхождение или (a) все вхождения?";
    ChoiceDeleteConfirm => "Confirm deletion. Delete (s)elected occurrence? Press (s) to confirm.", "Подтвердите удаление. Удалить (s) выбранное вхождение? Нажмите (s).";
    ChoiceExport => "Export to ICS: (1) one, (m) marked, (a) all?", "Экспорт в ICS: (1) одно, (m) отмеченные, (a) все?";
    ConfirmBulkDelete => "{} events will be deleted on the server. Continue? (y/n)", "{} событий будет удалено на сервере. Продолжить? (y/n)";

    NoEventsToExport => "No events to export", "Нет событий для экспорта";
    NoEventSelected => "No event selected", "Событие не выбрано";
    NoMarkedEvents => "No marked events (Space)", "Нет отмеченных событий (Space)";
    SyncOk => "Sync: {}", "Синхронизация: {}";
    SyncFailed => "Sync failed: {}", "Синхронизация не удалась: {}";
    ImportDone => "Import: {} ({} events, {} skipped)", "Импорт: {} ({} событий, {} пропущено)";
    ExportDone => "Exported events: {}", "Экспортировано событий: {}";
    NoteOpenFailed => "could not open note: {}", "не удалось открыть заметку: {}";
    NoteReadFailed => "could not read note: {}", "не удалось прочитать заметку: {}";
    NoteSaveFailed => "could not save note: {}", "не удалось сохранить заметку: {}";
    NoteCopied => "Note copied to clipboard", "Заметка скопирована в буфер обмена";
    NoteCopyFailed => "could not copy note: {}", "не удалось скопировать заметку: {}";
    WorkerStopped => "Worker stopped (pid {})", "Воркер остановлен (pid {})";
    WorkerNotRunning => "Worker is not running", "Воркер не запущен";
    WorkerStopFailed => "could not stop worker: {}", "не удалось остановить воркер: {}";
    WorkerDisabled => "notifications are disabled: [notify] command is empty in {}", "уведомления отключены: команда [notify] пуста в {}";
    ImportReadFailed => "Could not read {}: {}", "Не удалось прочитать {}: {}";

    ErrorStartBeforeEnd => "Invalid time: start time must come before end time!", "Недопустимое время: начало должно быть раньше окончания!";
    ErrorEndAfterStart => "Invalid date: end time must come after start time.", "Недопустимая дата: время окончания должно быть позже времени начала.";
    ErrorRecurrenceStartDay => "Repetition must begin on start day ({}); any change discarded.", "Повторение должно начинаться в день начала ({}); изменения отменены.";
    ErrInvalidStart => "Invalid start time.", "Недопустимое время начала.";
    ErrInvalidDateTime => "Invalid date or time.", "Недопустимая дата или время.";
    ErrInvalidTimeDuration => "Invalid time or duration.", "Недопустимое время или длительность.";
    ErrNotifyFormat => "Use format like 1h, 30m or 1h2m", "Используйте формат 1h, 30m или 1h2m";
    ErrInvalidDate => "Invalid date.", "Недопустимая дата.";
    ErrInvalidEndDate => "Invalid date: end time must come after start time.", "Недопустимая дата: время окончания должно быть позже времени начала.";

    ErrSuspendUi => "could not suspend interface: {}", "не удалось приостановить интерфейс: {}";
    ErrResumeUi => "could not restore terminal: {}", "не удалось вернуть терминал: {}";
    ErrEditorStart => "could not start editor: {}", "не удалось запустить редактор: {}";
    ErrEditorExit => "editor exited with an error: {}", "редактор завершился с ошибкой: {}";
    ErrClipboardProcess => "process exited with code {}", "процесс завершился с кодом {}";
    ErrNoteFileName => "invalid note file name", "недопустимое имя файла заметки";
    ErrTempNoteFile => "could not create temporary note file", "не удалось создать временный файл заметки";

    ErrEndBeforeStart => "appointment ends before it starts", "время окончания раньше времени начала";
    ErrSummaryLineBreak => "summary contains a line break", "описание содержит перевод строки";
    ErrAllDayMidnight => "all-day event does not start at midnight", "событие на весь день должно начинаться в полночь";
    ErrNegativeDuration => "negative duration", "отрицательная длительность";
    ErrInvalidNoteRef => "invalid note reference", "недопустимая ссылка на заметку";
    ErrRecurrenceInterval => "recurrence interval must be positive", "интервал повторения должен быть положительным";

    ConfigCreated => "configuration file created at {}; review the [notify] and [caldav] settings", "файл конфигурации создан: {}; проверьте настройки [notify] и [caldav]";
    ConfigNoCaldav => "config file has no [caldav] section", "в файле конфигурации нет раздела [caldav]";
    ConfigPasswordCmdRun => "could not run password_cmd", "не удалось запустить password_cmd";
    ConfigPasswordCmdFailed => "password_cmd failed with status {}", "password_cmd завершилась со статусом {}";
    ConfigPasswordCmdEmpty => "password_cmd returned an empty password", "password_cmd вернула пустой пароль";
    ConfigPasswordCmdUtf8 => "password_cmd output is not UTF-8", "вывод password_cmd не в кодировке UTF-8";
    ConfigPermissions => "could not set permissions on {}", "не удалось задать права на {}";
    ConfigCreateDir => "could not create config directory {}", "не удалось создать каталог конфигурации {}";
    ConfigCreate => "could not create {}", "не удалось создать {}";
    ConfigRead => "could not read {}", "не удалось прочитать {}";
    ConfigParse => "could not parse {}", "не удалось разобрать {}";
    ConfigUrlEmpty => "[caldav] url must not be empty", "адрес [caldav] url не должен быть пустым";

    UsageHeading => "Usage", "Использование";
    UsageInvocation => "{} [OPTIONS]", "{} [ПАРАМЕТРЫ]";
    UsageOptionsHeading => "Options", "Параметры";
    UsageExamplesHeading => "Examples", "Примеры";
    UsageImport => "import events from an iCalendar file", "импортировать события из файла iCalendar";
    UsageExport => "export events to iCalendar (-o FILE required)", "экспортировать события в iCalendar (нужен -o FILE)";
    UsageAll => "export all events (default for -x)", "экспортировать все события (по умолчанию для -x)";
    UsageId => "export all-day event with this apts id", "экспортировать событие на весь день с этим id apts";
    UsageDate => "export events occurring on DATE (YYYY-MM-DD)", "экспортировать события на ДАТУ (ГГГГ-ММ-ДД)";
    UsageOutput => "output file for -x", "выходной файл для -x";
    UsageNext => "print the next appointment within 24 hours", "показать ближайшее событие в течение 24 часов";
    UsageSync => "synchronize with CalDAV", "синхронизировать с CalDAV";
    UsageDryRun => "with --sync, print the deletion plan without deleting", "с --sync показать план удаления без удаления";
    UsageHelp => "print this help", "показать эту справку";
    UsageVersion => "print version", "показать версию";
    UsageStopWorker => "stop the background notification worker", "остановить фоновый воркер уведомлений";

    CliUnknownOption => "unknown option: {}\n\n{}", "неизвестный параметр: {}\n\n{}";
    CliInvalidDate => "invalid date: {}", "недопустимая дата: {}";
    CliInvalidId => "invalid id: {}", "недопустимый id: {}";
    CliOptionNeedsFile => "option {} requires a file", "параметр {} требует файл";
    CliOptionNeedsValue => "option {} requires a value", "параметр {} требует значение";
    CliModesExclusive => "options -i, -x, -n and --sync are mutually exclusive", "параметры -i, -x, -n и --sync взаимоисключающие";
    CliSelectorsExclusive => "--all, --id and --date are mutually exclusive", "параметры --all, --id и --date взаимоисключающие";
    CliExportNeedsOutput => "export requires -o FILE", "для экспорта нужен -o FILE";
    CliOutputNeedsExport => "-o requires -x", "параметр -o требует -x";
    CliDryRunNeedsSync => "--dry-run requires --sync", "параметр --dry-run требует --sync";
    CliReadFile => "could not read {}: {}", "не удалось прочитать {}: {}";
}

pub fn resolve_locale(
    lc_all: Option<&str>,
    lc_messages: Option<&str>,
    lang: Option<&str>,
) -> Locale {
    let value = [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())
        .unwrap_or("");
    let language = value
        .split(['_', '.', '@'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match language.as_str() {
        "ru" => Locale::Ru,
        _ => Locale::En,
    }
}

pub fn detect_locale() -> Locale {
    let read = |name: &str| env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    let all = read("LC_ALL");
    let messages = read("LC_MESSAGES");
    let lang = read("LANG");
    resolve_locale(all.as_deref(), messages.as_deref(), lang.as_deref())
}

pub fn current() -> Locale {
    static CURRENT: OnceLock<Locale> = OnceLock::new();
    *CURRENT.get_or_init(detect_locale)
}

pub fn tables(locale: Locale) -> &'static Tables {
    match locale {
        Locale::En => &EN,
        Locale::Ru => &RU,
    }
}

pub fn tr(locale: Locale, key: Key) -> &'static str {
    tables(locale).keys[key as usize]
}

/// Translate a template and replace its `{}` placeholders from left to right.
pub fn trf(locale: Locale, key: Key, args: &[&str]) -> String {
    let mut text = tr(locale, key).to_string();
    for arg in args {
        text = text.replacen("{}", arg, 1);
    }
    text
}

pub fn month_name(locale: Locale, month_zero_based: usize) -> &'static str {
    tables(locale).months[month_zero_based.min(11)]
}

pub fn month_genitive(locale: Locale, month_zero_based: usize) -> &'static str {
    tables(locale).months_genitive[month_zero_based.min(11)]
}

pub fn weekday_short(locale: Locale, monday_zero_based: usize) -> &'static str {
    tables(locale).weekdays[monday_zero_based.min(6)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_locale_precedence_and_language_prefix() {
        assert_eq!(
            resolve_locale(Some("ru_RU.UTF-8"), Some("en_US"), Some("de_DE")),
            Locale::Ru
        );
        assert_eq!(
            resolve_locale(Some(""), Some("ru_RU.UTF-8"), Some("en_US")),
            Locale::Ru
        );
        assert_eq!(resolve_locale(None, Some(""), Some("ru_RU")), Locale::Ru);
        assert_eq!(resolve_locale(Some("C.UTF-8"), None, None), Locale::En);
        assert_eq!(resolve_locale(Some("POSIX"), None, None), Locale::En);
        assert_eq!(resolve_locale(Some("fr_FR.UTF-8"), None, None), Locale::En);
        assert_eq!(resolve_locale(None, None, None), Locale::En);
    }

    #[test]
    fn english_and_russian_tables_have_identical_key_sets() {
        let en = tables(Locale::En);
        let ru = tables(Locale::Ru);
        assert_eq!(en.keys.len(), ru.keys.len());
        assert_eq!(en.keys.len(), ALL_KEYS.len());
        for (index, key) in ALL_KEYS.iter().enumerate() {
            assert_eq!(*key as usize, index);
            assert!(!en.keys[index].is_empty(), "{key:?} is empty in English");
            assert!(!ru.keys[index].is_empty(), "{key:?} is empty in Russian");
        }
        assert_eq!(en.months.len(), 12);
        assert_eq!(ru.months_genitive.len(), 12);
        assert_eq!(en.weekdays.len(), 7);
        assert_eq!(ru.weekdays.len(), 7);
    }

    #[test]
    fn formats_templates_and_dates() {
        assert_eq!(
            trf(Locale::Ru, Key::ExportDone, &["3"]),
            "Экспортировано событий: 3"
        );
        assert_eq!(month_name(Locale::Ru, 11), "Декабрь");
        assert_eq!(month_genitive(Locale::Ru, 11), "декабря");
        assert_eq!(month_name(Locale::En, 0), "January");
        assert_eq!(weekday_short(Locale::Ru, 3), "Чт");
        assert_eq!(weekday_short(Locale::En, 3), "Thu");
    }
}
