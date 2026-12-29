# Покрытие TDLib API

Состояние на 2026-12-29, TDLib 1.8.66 (`vendor/tdlib-rs/tl/api.tl`). Аудит только чтением: код не менялся, приложение не запускалось, на сервере ничего не проверялось.

Короткий ответ на вопрос «используем ли мы всё API»: нет, и не должны. Из 942 функций, доступных пользовательскому аккаунту, вызываются 353 (37 %). Из 589 невызываемых 213 не нужны настольному клиенту совсем (раздел 4), 376 — реальные или возможные функции клиента. Обязательного среди них немного: списки P0 и P1 в разделе 5.

## Как считалось

- **Мы**: все `functions::имя` в `src/` без `src/demo` (импортов-списков и псевдонимов модуля `functions` в коде нет, проверено). Варианты перечислений — по `Класс::Вариант`, по `use …::Класс::*` и по псевдонимам `as`.
- **Telegram X** (TGX): `TdApi.Имя` в `app/src/main/{java,kotlin}` и в подмодуле `vkryl/td`, ветка `main` на 2026-12-29.
- **Unigram**: `new Имя` в `Telegram/**/*.cs` для функций, слово `Имя` для вариантов перечислений, ветка по умолчанию на 2026-12-29.
- Обновления: разбор `match` в `src/model/client_state_session/mod.rs:624-971` и `src/model/client.rs:232-314`.
- Опции: таблица https://core.telegram.org/tdlib/options (206 имён) против строковых литералов в коде.

Оговорки:

1. Оба клиента собраны на своих версиях TDLib. Функция, переименованная между версиями, выглядит «не используется» — столбцы TGX и Unigram занижены, а не завышены.
2. TGX перечисляет все обновления и почти все опции в своих таблицах разбора, поэтому для обновлений и опций его столбец ничего не различает (184 из 184, 188 из 206).
3. `tdlib-rs` не генерирует определения с пометкой «for bots only»: 68 функций и 24 обновления в наших привязках отсутствуют физически.
4. «Обрабатывается» означает «есть ветка в коде», а не «работает»: ничего из найденного не проверялось на сервере (тестовый ДЦ недоступен, см. `ROADMAP.md`).

## 1. Сводка

### Функции

| | Число |
|---|---|
| Всего в схеме | 1010 |
| Только для ботов (не сгенерированы) | 68 |
| Доступны пользовательскому аккаунту | 942 |
| **Вызываем мы** | **353** |
| Вызывает TGX | 396 |
| Вызывает Unigram | 719 |
| Вызывают оба | 345 |
| Вызывает хотя бы один | 770 |
| Не вызывает никто из трёх | 232 (включая 68 для ботов) |

| Наши 353 | Число |
|---|---|
| есть в обоих клиентах | 220 |
| есть хотя бы в одном | 345 |
| только у нас | 8: `getChats`, `editStory`, `setStoryPrivacySettings`, `setReactionNotificationSettings`, `resetAuthenticationEmailAddress`, `sendCallLog`, `enableProxy`, `testProxy` |

| Не вызываем (657) | Число |
|---|---|
| вызывают и TGX, и Unigram | 125 |
| только TGX | 38 |
| только Unigram | 262 |
| никто | 232 |

Те же 657 по применимости: 281 не нужны (раздел 4, из них 68 для ботов), 376 — функции обычного клиента (приложение А).

### Обновления

| | Число |
|---|---|
| Всего в схеме | 184 |
| Только для ботов (не сгенерированы) | 24 |
| Приходят пользовательскому аккаунту | 160 |
| **Обрабатываем** | **84** (81 в сессии, 3 в `Client`: `AuthorizationState`, `ConnectionState`, `NotificationGroup`) |
| Явно отбрасываем | 76 (`client_state_session/mod.rs:880-969`) |
| из отброшенных использует Unigram | 65 |

Ветки `_ =>` в разборе нет: новая версия TDLib с новым обновлением не соберётся, пока его не разнесут. Это хорошо, но список отброшенных сейчас содержит обязательные вещи (раздел 3).

### Перечисления

| Класс | В схеме | У нас | TGX | Unigram | Чего нет у нас |
|---|---|---|---|---|---|
| `MessageContent` | 104 (2 для ботов) | 102 | 103 | 93 | — |
| `InputMessageContent` | 23 | 13 | 23 | 20 | `VideoNote`, `Venue`, `LiveLocation`, `Forwarded`, `Story`, `PaidMedia`, `Game`, `Invoice`, `StakeDice`, `RichMessage` |
| `InternalLinkType` | 57 | 57 | 57 | 49 | варианты разобраны, но 20 кончаются сообщением «пока не поддерживается» (`link_handler.rs:973-1119`) |
| `ChatAction` (показ) | 15 | 15 | 15 | 13 | отправляем только набор текста и запись голоса |
| `TextEntityType` | 23 | 23 | 23 | 23 | — |
| `ReplyMarkup` | 4 | 4 | 4 | 4 | — |
| `KeyboardButtonType` | 8 | 8 | 4 | 8 | `RequestUsers`, `RequestChat`, `RequestManagedBot`, `WebApp` — заглушки (`bot_keyboard.rs:235-239`) |
| `InlineKeyboardButtonType` | 10 | 10 | 10 | 10 | `LoginUrl` и `WebApp` открывают ссылку в браузере (`bubble.rs:847-853`), `CallbackWithPassword` — заглушка (`bubble.rs:909`) |
| `AuthorizationState` | 13 | 13 | 13 | 12 | `WaitPremiumPurchase` не имеет экрана (`client_state_auth.rs:127`) |
| `ChatEventAction` | 53 | 53 | 53 | 50 | — |
| `ConnectionState` | 5 | 1 | 5 | 5 | различаем только `Ready` / не `Ready` |
| `ChatActionBar` | 6 | 0 | 6 | 6 | всё |
| `SuggestedAction` | 17 | 0 | 6 | 17 | всё |
| `PushMessageContent` | 46 | 0 | 46 | 0 | не нужно: пушей на настольном Linux нет |
| `NotificationType` | 4 | 2 | 4 | 1 | `NewSecretChat`, `NewPushMessage` |
| `UserPrivacySetting` | 14 | 13 | 14 | 14 | `AllowUnpaidMessages` |
| `PremiumFeature` | 29 | 29 | 0 | 27 | — |
| `SearchMessagesFilter` | 19 | 12 | 15 | 17 | `UnreadMention`, `UnreadReaction`, `UnreadPollVote`, `VideoNote`, `Poll`, `Empty`, `FailedToSend` |
| `InputFile` | 4 | 2 | 4 | 3 | `Remote`, `Generated` |

### Опции

| | Число |
|---|---|
| Документировано | 206 (28 записываемых) |
| Читаем или пишем мы | 12 (+ `storage_max_time_from_last_access`, которой нет в таблице) |
| Упоминает TGX | 188 |
| Упоминает Unigram | 196 |

Наши: `online` (`model/client.rs:190`), `notification_group_count_max` (`client_state_session/mod.rs:125`), `use_storage_optimizer` (`storage_usage_page.rs:405`), `language_pack_id`, `localization_target` (`language_page.rs:94,126`), `disable_animated_emoji`, `ignore_sensitive_content_restrictions`, `can_ignore_sensitive_content_restrictions` (`appearance_page.rs:197-249`), `is_premium` (`stories/post.rs:74`), `paid_message_star_count_max` (`business/mod.rs:710`), `poll_open_period_max` (`poll_dialog.rs:230`), `version` (`main.rs:46`).

`updateOption` отбрасывается (`client_state_session/mod.rs:938`), значения опций нигде не хранятся. Что из этого следует — в разделе 3.

## 2. Обязательные пробелы

Здесь только то, что видит пользователь обычного аккаунта и что есть в TGX, в Unigram или в обоих. Каждая строка проверена по нашему коду: функций из столбца «Функции и обновления» в `src/` нет (0 вхождений), если не оговорено иное.

Размер: S — до дня, M — несколько дней, L — неделя и больше. Столбец «Кто» — T (TGX), U (Unigram).

### Вход, пароль, безопасность аккаунта

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Забыл облачный пароль, уже войдя: нельзя ни восстановить по почте, ни запустить сброс через 7 дней, ни отменить сброс | `requestPasswordRecovery`, `checkPasswordRecoveryCode`, `recoverPassword`, `resetPassword`, `cancelPasswordReset`, `getRecoveryEmailAddress` | T U | `ui/session/settings/two_step_page.rs` | M | P1 |
| Новый вход на другом устройстве не подтверждается: нет плашки «Это вы?» | `updateUnconfirmedSession`, `confirmSession` (отказ — уже имеющийся `terminateSession`) | U | `client_state_session/mod.rs:934`, плашка в `ui/session/sidebar/mod.rs` | S | P1 |
| Обновлённые условия использования не показываются и не принимаются | `updateTermsOfService`, `acceptTermsOfService` | U | `client_state_session/mod.rs:933`, диалог в `ui/session/mod.rs` | S | P1 |
| Смена номера телефона | `sendPhoneNumberCode` с `phoneNumberCodeTypeChange` (сейчас только `ConfirmOwnership`, `link_handler.rs:790`), `resendPhoneNumberCode` | T | новая страница в `ui/session/settings/`, вход из `privacy_page.rs` | M | P1 |
| Кнопка бота «Войти через Telegram» открывает адрес без авторизации | `getLoginUrlInfo`, `getLoginUrl` — сейчас `open_external_link` (`bubble.rs:847`) | T U | `message_row/bubble.rs`, диалог подтверждения уже есть в `link_handler.rs:203` | S | P1 |
| Кнопка с подтверждением паролем (передача владения ботом и т. п.) | `inlineKeyboardButtonTypeCallbackWithPassword` → `getCallbackQueryAnswer` с `callbackQueryPayloadDataWithPassword` (`bubble.rs:909` — заглушка) | T U | `message_row/bubble.rs` | S | P2 |
| Ключи доступа (passkey) для входа | `getAuthenticationPasskeyParameters`, `checkAuthenticationPasskey`, `getPasskeyParameters`, `addLoginPasskey`, `getLoginPasskeys`, `removeLoginPasskey` | T U | `ui/login/`, `settings/privacy_page.rs` | L (нужен WebAuthn на платформе) | P2 |
| Страна на экране входа не подставляется | `getCountryCode` | T U | `ui/login/phone_number.rs` | S | P2 |
| Подсказки сервера: проверь пароль, проверь номер, задай день рождения, добавь почту | `updateSuggestedActions`, `hideSuggestedAction` | T U | `client_state_session/mod.rs:935`, плашка в боковой панели | M | P2 |
| Заморозка аккаунта не показывается | `updateFreezeState` | U | `client_state_session/mod.rs:931` | S | P2 |
| Полное удаление локальных данных аккаунта без выхода на сервере | `destroy` | T U | `model/client.rs` | S | P2 |

### Соединение и сеть

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Не видно, что клиент не в сети, соединяется или догоняет обновления: `updateConnectionState` сведён к булеву флагу, который читает только менеджер прокси | `updateConnectionState` (все 5 состояний) | T U | `model/client.rs:305-308`, заголовок боковой панели `ui/session/sidebar/mod.rs` | S | **P0** |
| После смены сети или сна TDLib ждёт собственных таймаутов | `setNetworkType` по сигналу `gio::NetworkMonitor` (он уже используется в `model/auto_download.rs:78`) | T U | `model/client.rs` | S | P1 |
| Служебные оповещения сервера (всплывающие сообщения, предупреждения) теряются | `updateServiceNotification` | T U | `client_state_session/mod.rs:924`, диалог в `ui/session/mod.rs` | S | **P0** |

### Отправка и правка сообщений

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Текст длиннее лимита не отправляется: лимиты не читаются, длинное сообщение не делится, подпись не проверяется | опции `message_text_length_max`, `message_caption_length_max` (через `updateOption`) | T U | `content/chat_action_bar/sending.rs`, `components/message_entry.rs` | S | **P0** |
| Нельзя заменить фото, видео или файл в отправленном сообщении | `editMessageMedia` | T U | `content/chat_action_bar/sending.rs`, `send_media_window.rs` | M | P1 |
| Нельзя писать от имени канала или анонимного администратора | `getChatAvailableMessageSenders`, `setChatMessageSender`, `updateChatMessageSender` (отброшено, `mod.rs:905`) | T U | `model/chat.rs`, кнопка в `content/chat_action_bar/panel.rs` | M | P1 |
| Видеосообщения (кружки) не записываются и не отправляются | `inputMessageVideoNote` | T U | `content/compose/` (рядом с `voice_recorder.rs`) | L | P1 |
| Пересылка без имени автора и без подписи | `forwardMessages` вызывается с `send_copy = false, remove_caption = false` (`forward_window.rs:212-219`) | T U | `content/forward_window.rs` | S | P2 |
| Трансляция геопозиции, место (venue) | `inputMessageLiveLocation`, `editMessageLiveLocation`, `inputMessageVenue`, `updateActiveLiveLocationMessages` | T U | `content/compose/location_dialog.rs` | M | P2 |
| Поделиться историей в чат | `inputMessageStory` | T U | `stories/viewer.rs` | S | P2 |
| Очистить все черновики | `clearAllDraftMessages` | T U | `settings/data_storage_page.rs` | S | P2 |
| Перевод произвольного текста (не сообщения) | `translateText` | T U | `content/message_menu_actions.rs` | S | P2 |

### Чтение, ответы, навигация

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Цитата ответа пустая, если исходный чат клиенту неизвестен (чат «Ответы», комментарии): берём `getMessage` только из известных чатов (`reply.rs:143-165`) | `getRepliedMessage` | T U | `content/message_row/reply.rs`, `model/chat.rs:870` | S | P1 |
| Нет кнопки перехода к непрочитанному упоминанию и к реакции; реакции помечаются прочитанными разом при открытии чата (`keyboard_nav.rs:29-40`) | `searchChatMessages` с `searchMessagesFilterUnreadMention` / `UnreadReaction` | T U | `content/chat_history.rs` (кнопки над «вниз») | M | P1 |
| Панель у нового чата от незнакомца: «Пожаловаться на спам», «Заблокировать», «Добавить в контакты», «Поделиться номером», заявка на вступление | `updateChatActionBar` (отброшено, `mod.rs:902`), `removeChatActionBar`; действия уже есть (`reportChat`, `setMessageSenderBlockList`, `addContact`, `sharePhoneNumber`) | T U | `model/chat.rs`, панель в `content/chat_history.rs` | M | P1 |
| Расшифровка голосовых и кружков | `recognizeSpeech`, `rateSpeechRecognition`, `updateSpeechRecognitionTrial` (отброшено, `mod.rs:961`) | U | `message_row/voice_note.rs`, `video_note.rs` | M | P1 |
| Снять все закрепления | `unpinAllChatMessages` | T U | окно закреплённых в `content/chat_history.rs` | S | P1 |
| Счётчик «N в сети» в шапке группы | `updateChatOnlineMemberCount` (отброшено, `mod.rs:914`) | T U | `model/chat.rs`, `components/chat_title.rs` | S | P2 |
| Календарь в поиске, позиция «N из M», быстрая прокрутка общих медиа по датам | `getChatMessageCalendar`, `getChatMessagePosition`, `getChatSparseMessagePositions` | U | `content/chat_history/search.rs`, `profile/shared_media.rs` | M | P2 |
| Поиск по секретным чатам | `searchSecretMessages` | T U | `sidebar/search/mod.rs` | S | P2 |
| Похожие каналы и боты | `getChatSimilarChats`, `getChatSimilarChatCount`, `openChatSimilarChat`, `getBotSimilarBots`, `openBotSimilarBot` | T U | `content/chat_info_window.rs` | M | P2 |
| Нажатие на анимированный эмодзи (общая анимация у собеседника) | `clickAnimatedEmojiMessage`, `updateAnimatedEmojiMessageClicked` (отброшено, `mod.rs:896`) | U | `message_row/sticker.rs` | S | P2 |
| Источник просмотра: для ветки комментариев и результатов поиска передаётся `None` | `viewMessages` с `messageSourceMessageThreadHistory`, `Search` и др. (`chat_history.rs:4267-4276` знает только `ForumTopicHistory`) | T U | `content/chat_history.rs` | S | P2 |

### Опросы, реакции, стикеры

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Не видно, кто как проголосовал; автор не может остановить опрос | `getPollVoters`, `stopPoll` | T U | `message_row/poll.rs` | S | P1 |
| Администратор не может задать разрешённые реакции чата | `setChatAvailableReactions` (обновление `updateChatAvailableReactions` уже обрабатывается) | T U | `profile/edit_chat.rs` | S | P1 |
| Нельзя добавить стикер в избранное (убрать можно: `content_picker.rs:643`) | `addFavoriteSticker` | T U | `message_menu_actions.rs`, `content_picker.rs` | S | P1 |
| Подсказка стикеров по набранному эмодзи | `getStickers` | T U | `components/message_entry.rs` | S | P1 |
| Очистить недавние стикеры, поиск по своим наборам, категории эмодзи | `clearRecentStickers`, `searchInstalledStickerSets`, `getEmojiCategories` | T U | `content/content_picker.rs` | S | P2 |
| Открытый выбор стикеров и GIF не обновляется при изменениях с другого устройства | `updateInstalledStickerSets`, `updateRecentStickers`, `updateFavoriteStickers`, `updateSavedAnimations` (отброшены, `mod.rs:944-948`) | T U | `content/content_picker.rs` | S | P2 |
| Анимация реакции и эффекты сообщений | `getCustomEmojiReactionAnimations`, `getMessageEffect`, `updateAvailableMessageEffects` | T U | `message_row/reactions.rs` | M | P2 |
| Жалоба на реакцию, удаление реакций участника | `reportMessageReactions`, `deleteMessageReactionsFromSender` | U | `content/message_menu_people.rs` | S | P2 |
| Дополнить опрос или чек-лист | `addPollOption`, `deletePollOption`, `addChecklistTasks`, `editMessageChecklist` | U | `message_row/poll.rs`, `checklist.rs` | M | P2 |
| Метки «Избранного» | `getSavedMessagesTags`, `setSavedMessagesTagLabel`, `updateSavedMessagesTags` | U | `ui/session/saved_messages/` | M | P2 |

### Уведомления

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Закрытое пользователем уведомление остаётся в TDLib активным: группа не уменьшается, уведомление может вернуться | `removeNotification`, `removeNotificationGroup` | T U | `application.rs:751-794` (там же, где `send_notification` / `withdraw_notification`) | S | P1 |
| Правка сообщения не обновляет показанное уведомление | `updateNotification` (отброшено, `mod.rs:921`) | T U | `application.rs` | S | P2 |
| Сброс всех настроек уведомлений | `resetAllNotificationSettings` | T U | `settings/notifications_page.rs` | S | P2 |
| Свои звуки уведомлений | `addSavedNotificationSound`, `removeSavedNotificationSound` (список `getSavedNotificationSounds` уже читается) | U | `settings/notifications_page.rs` | S | P2 |

### Профиль и приватность

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Нельзя удалить своё фото профиля | `deleteProfilePhoto` | T U | `profile/own_profile.rs`, `profile/photo_gallery.rs` | S | P1 |
| Автоудаление по умолчанию для новых чатов | `getDefaultMessageAutoDeleteTime`, `setDefaultMessageAutoDeleteTime` | U | `settings/privacy_page.rs` | S | P1 |
| Таймер автоудаления открытого чата устаревает: читается разовым `getChat` (`secret_chat/timer.rs:85`, `edit_chat.rs:402`) | `updateChatMessageAutoDeleteTime` (отброшено, `mod.rs:906`) | T U | `model/chat.rs` | S | P1 |
| В списке устройств клиент называется «Desktop» | `setTdlibParameters.device_model` (`model/client.rs:172`) | T U | `model/client.rs` | S | P1 |
| Близкие друзья (для историй) | `getCloseFriends`, `setCloseFriends` | U | `contacts_window/` | S | P2 |
| Несколько имён пользователя: порядок и включение | `toggleUsernameIsActive`, `reorderActiveUsernames` | T U | `profile/own_profile.rs` | S | P2 |
| Фото и заметка для контакта, предложить фото | `setUserPersonalProfilePhoto`, `suggestUserProfilePhoto`, `setUserNote` | U | `content/chat_info_window.rs` | M | P2 |
| Своя ссылка и QR-код | `getUserLink` | U | `profile/own_profile.rs` | S | P2 |
| Приватность платных сообщений | `userPrivacySettingAllowUnpaidMessages`, `allowUnpaidMessagesFromUser` | T U | `settings/privacy_rule_page.rs` | S | P2 |
| Настройки архива | `getArchiveChatListSettings`, `setArchiveChatListSettings` | T U | `settings/privacy_page.rs` | S | P2 |
| Сохранённые платёжные данные | `deleteSavedOrderInfo`, `deleteSavedCredentials` | T U | `settings/privacy_page.rs` | S | P2 |

### Список чатов и папки

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Порядок закреплённых чатов не меняется | `setPinnedChats` | T U | `sidebar/chat_list.rs` | M | P2 |
| Новые чаты в общей папке не предлагаются; при удалении папки не спрашивают, из каких чатов выйти | `getChatFolderNewChats`, `processChatFolderNewChats`, `getChatFolderChatsToLeave`, `editChatFolderInviteLink` | T U | `sidebar/chat_folder/` | M | P2 |
| «Прочитать всё» для списка или папки | `readChatList` | U | `sidebar/chat_folder/` | S | P2 |
| Частые собеседники в поиске и при пересылке | `getTopChats`, `removeTopChat`, `removeRecentlyFoundChat` | T U | `sidebar/search/mod.rs`, `forward_window.rs` | S | P2 |
| Состав папок чата устаревает | `updateChatAddedToList`, `updateChatRemovedFromList` (отброшены, `mod.rs:900-901`), `getChatListsToAddChat` | T U | `model/chat.rs`, `sidebar/row/menu_actions.rs` | S | P2 |

### Управление группой и каналом

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Группа обсуждений канала | `setChatDiscussionGroup`, `getSuitableDiscussionChats` | T U | `profile/edit_chat.rs` | M | P2 |
| Заявки на вступление, скрытые участники, антиспам, защита содержимого, тихая отправка по умолчанию | `toggleSupergroupJoinByRequest`, `toggleSupergroupJoinToSendMessages`, `toggleSupergroupHasHiddenMembers`, `toggleSupergroupHasAggressiveAntiSpamEnabled`, `toggleChatHasProtectedContent`, `toggleChatDefaultDisableNotification` | T U | `profile/edit_chat.rs` | M | P2 |
| Передача владения | `canTransferOwnership`, `transferChatOwnership` | T U | `profile/admin_rights.rs` | M | P2 |
| Кто вступил по ссылке | `getChatInviteLinkMembers`, `getChatInviteLinkCounts` | T U | `profile/invite_links.rs` | S | P2 |
| Статистика канала и сообщения | `getChatStatistics`, `getMessageStatistics`, `getStatisticalGraph`, `getMessagePublicForwards` | T U | новое окно в `profile/` | L | P2 |
| Удалить всё от участника одним запросом (сейчас поиск и удаление пачками, `message_delete_dialog.rs:156`) | `deleteChatMessagesBySender` | T U | `content/message_delete_dialog.rs` | S | P2 |
| Преобразовать группу в супергруппу; открыть чат по идентификатору группы | `upgradeBasicGroupChatToSupergroupChat`, `createBasicGroupChat`, `createSupergroupChat`, `createSecretChat` | T U | `profile/edit_chat.rs`, `ui/session/mod.rs` | S | P2 |
| Плашка заявок на вступление у администратора | `updateChatPendingJoinRequests` (отброшено, `mod.rs:907`) | T U | `content/chat_history.rs` | S | P2 |
| Лимит публичных ссылок: список своих публичных чатов | `getCreatedPublicChats` | T U | `profile/edit_chat.rs` | S | P2 |

### Боты и мини-приложения

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Мини-приложения не открываются: кнопки, меню бота, ссылки (уже в `ROADMAP.md`, этап 3) | `openWebApp`, `closeWebApp`, `getWebAppUrl`, `getWebAppLinkUrl`, `getMainWebApp`, `sendWebAppData`, `getWebAppPlaceholder`, `getAttachmentMenuBot`, `toggleBotIsAddedToAttachmentMenu`, `updateAttachmentMenuBots`, `updateWebAppMessageSent` | U (частично T) | новый каталог `ui/session/web_app/` на WebKitGTK; входы — `bubble.rs:850`, `bot_keyboard.rs:238`, `inline_bots.rs:390`, `link_handler.rs:975` | L | P1 |
| Кнопки «выбрать пользователя / чат» | `shareUsersWithBot`, `shareChatWithBot` | U | `chat_action_bar/bot_keyboard.rs:235` | M | P2 |
| Вход на сайты через Telegram | `getOauthLinkInfo`, `acceptOauthRequest`, `declineOauthRequest`, `updateNewOauthRequest` | U | `link_handler.rs:1028` | M | P2 |

### Файлы и медиа

| Что теряет пользователь | Функции и обновления | Кто | Куда | Размер | Приоритет |
|---|---|---|---|---|---|
| Удалить один загруженный файл из кеша | `deleteFile` | T U | `message_row/document/`, `settings/downloads_page.rs` | S | P2 |
| Имя файла для «Сохранить как» | `getSuggestedFileName` | T U | `content/media_viewer.rs` | S | P2 |
| Быстрая оценка занятого места | `getStorageStatisticsFast` | T U | `settings/data_storage_page.rs` | S | P2 |
| Перемотка недокачанного видео | `getFileDownloadedPrefixSize` | T | `message_row/video.rs` | M | P2 |
| Фон из ссылки, удаление своих фонов, фон отдельного чата | `searchBackground`, `removeInstalledBackground`, `resetInstalledBackgrounds`, `setChatBackground`, `deleteChatBackground` | T U | `settings/backgrounds_page.rs`, `link_handler.rs:991` | M | P2 |

### Истории, звонки, подарки

Основные сценарии есть. Не хватает дополнений, все P2:

| Область | Чего нет | Кто |
|---|---|---|
| Истории | альбомы (9 функций), жалоба (`reportStory`), свои реакции (`getStoryAvailableReactions`), закрепление (`setChatPinnedStories`), выбор канала для публикации (`getChatsToPostStories`), прямые эфиры (11 функций) | U |
| Групповые звонки | показ экрана, запись, своё видео, сообщения в звонке, выбор «от чьего имени» (`getVideoChatAvailableParticipants`, `setVideoChatDefaultParticipant`), RTMP-потоки | U |
| Подарки | улучшение, передача, перепродажа, коллекции, настройки приёма (32 функции) | U |
| Темы форума | ссылка на тему, порядок закреплённых, «прочитать всё» в теме, снять закрепления (7 функций) | U |
| Личные сообщения каналов | весь раздел (11 функций) | U |
| Быстрые ответы | порядок, правка, альбомы (5 функций) | U |

## 3. Риски корректности

Что требует контракт TDLib и что делает код.

### В порядке

| Требование | Где |
|---|---|
| `openChat` / `closeChat` при показе и уходе | `content/chat_history.rs:1156`, `:818`, `:1052` |
| `viewMessages` для видимых сообщений | `content/chat_history.rs:4275`; темы форума — `model/chat.rs:1001`, `:1035` |
| `setOption online` по активности окна | `model/client.rs:188-204`, `ui/client_manager_view.rs:120`, `:279` |
| `openMessageContent` для медиа, голосовых, одноразовых | `content/media_viewer.rs:578`, `message_row/blocks.rs:101`, `model/audio_player.rs:468` |
| `readAllChatMentions`, `readAllChatReactions` | `sidebar/row/mod.rs:429`, `model/chat.rs:573` |
| `sendChatAction` с паузой 5 с, с учётом темы | `chat_action_bar/composer_actions.rs:150-180`, `recording.rs:224` |
| `getChatHistory`: конец истории определяется по пустому ответу, а не по неполной странице | `model/chat.rs:894`, `model/chat_history_model.rs:396`, `:488` |
| `loadChats`: ошибка 404 — конец списка | `model/chat_list.rs:246-251` |
| `setTdlibParameters`: базы файлов, чатов, сообщений и секретные чаты включены | `model/client.rs:160-176` |
| `updateFile` для отправки: ход загрузки на сервер | `client_state_session/mod.rs:758`, `message_row/document/file_status.rs:22` |
| Выход: `logOut`; завершение: `td_json_client_destroy` после остановки цикла приёма (закрывает экземпляр сам) | `model/client.rs:208`, `model/client_manager.rs:331-341` |
| Все 13 состояний авторизации разобраны | `model/client.rs:237-303`, `model/client_state_auth.rs:68-130` |
| Разбор `Update` без `_ =>` | `client_state_session/mod.rs:627-971` |

### Нарушения и пропуски

| № | Что | Где | Последствие | Приоритет |
|---|---|---|---|---|
| 1 | `updateConnectionState` сведён к `Ready` / не `Ready`, в интерфейсе не показан | `model/client.rs:305-308`; читает только `model/proxy_manager.rs:203` | без сети клиент выглядит рабочим | P0 |
| 2 | `updateServiceNotification` отброшено | `client_state_session/mod.rs:924` | теряются сообщения сервера, которые клиент обязан показать | P0 |
| 3 | `updateOption` отброшено, лимиты не применяются; длинный текст не делится | `client_state_session/mod.rs:938`; в `chat_action_bar/` и `message_entry.rs` проверок длины нет | отправка текста длиннее `message_text_length_max` кончается ошибкой; то же для подписи, числа закреплённых (`pinned_chat_count_max`), числа папок | P0 |
| 4 | `updateTermsOfService` отброшено, `acceptTermsOfService` не вызывается | `mod.rs:933` | условия не принимаются; сервер ждёт принятия или удаления аккаунта | P1 |
| 5 | `updateUnconfirmedSession` отброшено, `confirmSession` нет | `mod.rs:934` | новый вход остаётся неподтверждённым | P1 |
| 6 | `updateChatActionBar` отброшено, `removeChatActionBar` нет | `mod.rs:902` | нет панели спама и блокировки для чатов от незнакомцев | P1 |
| 7 | Закрытие уведомления не сообщается TDLib | `application.rs:751-794`: `removeNotification*` — 0 вхождений | состояние групп уведомлений расходится с показанным | P1 |
| 8 | Рекламные сообщения: показ есть, нажатие не сообщается | `model/sponsored_message.rs:66` (`getChatSponsoredMessages`); `clickChatSponsoredMessage` — 0 вхождений | нарушение правил показа рекламы; нет «пожаловаться» и «почему я это вижу» | P1 |
| 9 | Кнопка `LoginUrl` открывает адрес напрямую | `message_row/bubble.rs:847` | вход на сайт через бота не работает; пользователю не показывают, кому уйдут данные | P1 |
| 10 | `setNetworkType` не вызывается | 0 вхождений | медленное переподключение после смены сети; статистика сети вся в одной категории | P1 |
| 11 | `device_model = "Desktop"`, `system_version` пуст | `model/client.rs:172-173` | в «Устройствах» сеанс не отличить от других | P1 |
| 12 | `updateChatMessageAutoDeleteTime`, `updateChatMessageSender`, `updateChatHasProtectedContent`, `updateChatDefaultDisableNotification`, `updateChatEmojiStatus`, `updateChatAccentColors`, `updateChatBackground`, `updateChatTheme` отброшены | `mod.rs:899-912` | поля чата верны только на момент `updateNewChat`; фон дочитывается отдельным `getChat` (`content/background.rs:573-585`), остальное устаревает | P1 для автоудаления и отправителя, P2 для остального |
| 13 | Реакции помечаются прочитанными при открытии чата, без просмотра | `ui/session/keyboard_nav.rs:29-40` | значок реакции исчезает, хотя пользователь её не видел | P2 |
| 14 | `viewMessages`: источник передаётся только для тем форума | `content/chat_history.rs:4267-4272` | в ветке комментариев и в поиске TDLib угадывает источник сам | P2 |
| 15 | `updateNotification`, `updateActiveNotifications`, `updateHavePendingNotifications` отброшены | `mod.rs:921-923` | после перезапуска активные уведомления не восстанавливаются; при выходе клиент не ждёт отложенных | P2 |
| 16 | `notificationTypeNewSecretChat` не показывается | `application.rs:682`, `:722` разбирают только `NewMessage` и `NewCall` | нет уведомления о новом секретном чате | P2 |
| 17 | `updateSuggestedActions`, `updateFreezeState`, `updateAgeVerificationParameters`, `updateContactCloseBirthdays`, `updateSpeechRecognitionTrial`, `updateAnimatedEmojiMessageClicked` отброшены | `mod.rs:896`, `:931-936`, `:961` | соответствующих плашек и действий нет | P2 |
| 18 | `updateMessageFactCheck`, `updateMessageSuggestedPostInfo`, `updateVideoPublished`, `updateMessageContainsUnreadPollVotes`, `updateTopicMessageCount` отброшены | `mod.rs:888-918` | сообщение на экране не обновляется до перезагрузки истории | P2 |
| 19 | База не шифруется: `database_encryption_key` пуст | `model/client.rs:164` | локальная база читается любым процессом пользователя | P2 |
| 20 | `forwardMessages` всегда с `send_copy = false` | `content/forward_window.rs:217-218`, `sidebar/row/mod.rs:272` | нет пересылки без автора | P2 |

## 4. Неприменимо

281 функция из 657 невызываемых не нужна настольному клиенту обычного пользователя.

| Группа | Функций |
|---|---|
| Только для ботов (не сгенерированы привязками) | 68 |
| Служебные и отладочные: журнал, JSON, языковые пакеты TDLib, импорт истории, генерация файлов, настройки встроенного браузера | 65 |
| Доходы, партнёрские программы, TON, аукционы подарков, реклама в видео | 38 |
| Владельцам ботов: имя, описание, превью, управляемые боты | 25 |
| Авторам наборов стикеров | 16 |
| ИИ-составление текста, стили, «богатые» сообщения | 16 |
| Покупки через магазины приложений | 15 |
| Мобильное: пуши, Firebase, синхронизация телефонной книги, автосохранение в галерею | 15 |
| `test*` | 12 |
| Telegram Passport | 11 |

Обновления: 24 только для ботов. Из 76 отброшенных пользовательских не нужны сейчас `updateFileGenerationStart/Stop` (файлы не генерируем), `updateLanguagePackStrings` (перевод через gettext), `updateAutosaveSettings`, `updateWebBrowserSettings`, `updateApplicationVerificationRequired`, `updateApplicationRecaptchaVerificationRequired`, `updateStarRevenueStatus`, `updateGramRevenueStatus`, `updateChatRevenueAmount`, `updateOwnedGramCount`, `updateGiftAuctionState`, `updateActiveGiftAuctions`, `updateStakeDiceState`, `updateTextCompositionStyles`, `updateChatBusinessBotManageBar`, `updateCommunity`, `updateMessageSendAcknowledged`.

Перечисления: `PushMessageContent` (46 вариантов) нужен только при приёме пушей.

Полные списки — в приложении Б.

## 5. План

Порядок внутри списка — по отношению пользы к объёму.

### P0

| № | Что сделать | Функции и обновления | Файлы | Размер |
|---|---|---|---|---|
| 1 | Состояние соединения в шапке боковой панели: «Ожидание сети», «Соединение с прокси», «Соединение», «Обновление» | `updateConnectionState` | `model/client.rs:305`, `ui/session/sidebar/mod.rs` | S |
| 2 | Показ служебных оповещений сервера | `updateServiceNotification` | `client_state_session/mod.rs:924`, `ui/session/mod.rs` | S |
| 3 | Хранилище опций в сессии и лимиты длины: деление длинного текста, запрет длинной подписи | `updateOption`: `message_text_length_max`, `message_caption_length_max`, затем `pinned_chat_count_max`, `chat_folder_count_max`, `bio_length_max` | `client_state_session/mod.rs:938`, `chat_action_bar/sending.rs`, `components/message_entry.rs` | S |

### P1

| № | Что сделать | Функции и обновления | Файлы | Размер |
|---|---|---|---|---|
| 1 | Подтверждение нового входа | `updateUnconfirmedSession`, `confirmSession` | `mod.rs:934`, `sidebar/mod.rs` | S |
| 2 | Принятие условий использования | `updateTermsOfService`, `acceptTermsOfService` | `mod.rs:933`, `ui/session/mod.rs` | S |
| 3 | Сообщать TDLib о закрытых уведомлениях | `removeNotification`, `removeNotificationGroup` | `application.rs:751-794` | S |
| 4 | Тип сети по `gio::NetworkMonitor` | `setNetworkType` | `model/client.rs` | S |
| 5 | Имя устройства и версия системы | `setTdlibParameters` | `model/client.rs:172-173` | S |
| 6 | Цитата ответа из неизвестного чата | `getRepliedMessage` | `message_row/reply.rs:143-165` | S |
| 7 | Кнопка входа через бота | `getLoginUrlInfo`, `getLoginUrl` | `message_row/bubble.rs:847` | S |
| 8 | Реклама: нажатие и жалоба | `clickChatSponsoredMessage`, `reportChatSponsoredMessage` | `model/sponsored_message.rs`, `message_row/bubble.rs:595` | S |
| 9 | Кто голосовал, остановка опроса | `getPollVoters`, `stopPoll` | `message_row/poll.rs` | S |
| 10 | Избранные стикеры и подсказка по эмодзи | `addFavoriteSticker`, `getStickers` | `content_picker.rs`, `message_menu_actions.rs`, `message_entry.rs` | S |
| 11 | Удаление фото профиля, снятие всех закреплений | `deleteProfilePhoto`, `unpinAllChatMessages` | `profile/photo_gallery.rs`, `content/chat_history.rs` | S |
| 12 | Разрешённые реакции чата | `setChatAvailableReactions` | `profile/edit_chat.rs` | S |
| 13 | Автоудаление: значение по умолчанию и живое обновление таймера | `getDefaultMessageAutoDeleteTime`, `setDefaultMessageAutoDeleteTime`, `updateChatMessageAutoDeleteTime` | `settings/privacy_page.rs`, `model/chat.rs`, `mod.rs:906` | S |
| 14 | Панель действий для нового чата | `updateChatActionBar`, `removeChatActionBar` | `mod.rs:902`, `model/chat.rs`, `content/chat_history.rs` | M |
| 15 | Переход к упоминанию и к реакции | `searchChatMessages` с фильтрами `UnreadMention`, `UnreadReaction`; убрать массовое чтение из `keyboard_nav.rs:29-40` | `content/chat_history.rs` | M |
| 16 | Отправка от имени канала | `getChatAvailableMessageSenders`, `setChatMessageSender`, `updateChatMessageSender` | `mod.rs:905`, `model/chat.rs`, `chat_action_bar/panel.rs` | M |
| 17 | Замена медиа при правке | `editMessageMedia` | `chat_action_bar/sending.rs`, `send_media_window.rs` | M |
| 18 | Восстановление и сброс облачного пароля | `requestPasswordRecovery`, `checkPasswordRecoveryCode`, `recoverPassword`, `resetPassword`, `cancelPasswordReset`, `getRecoveryEmailAddress` | `settings/two_step_page.rs` | M |
| 19 | Смена номера телефона | `sendPhoneNumberCode` (`Change`), `checkPhoneNumberCode`, `resendPhoneNumberCode` | новая страница в `ui/session/settings/` | M |
| 20 | Расшифровка голосовых | `recognizeSpeech`, `rateSpeechRecognition`, `updateSpeechRecognitionTrial` | `message_row/voice_note.rs`, `video_note.rs`, `mod.rs:961` | M |
| 21 | Запись и отправка кружков | `inputMessageVideoNote` | `content/compose/` | L |
| 22 | Мини-приложения | `openWebApp`, `closeWebApp`, `getWebAppUrl`, `getWebAppLinkUrl`, `getMainWebApp`, `sendWebAppData`, `getAttachmentMenuBot`, `toggleBotIsAddedToAttachmentMenu`, `updateAttachmentMenuBots`, `updateWebAppMessageSent` | новый `ui/session/web_app/` | L |

P2 — все остальные строки раздела 2.

## Приложение А. Невызываемые функции обычного клиента (376)

После имени: `T` — вызывает TGX, `U` — вызывает Unigram, `·` — нет.

| Область | Число | Функции |
|---|---|---|
| Вход, пароль, аккаунт | 31 | `getAuthenticationPasskeyParameters` TU, `checkAuthenticationPasskey` TU, `checkAuthenticationPasswordRecoveryCode` ·U, `reportAuthenticationCodeMissing` ··, `close` TU, `destroy` TU, `isLoginEmailAddressRequired` ··, `getRecoveryEmailAddress` TU, `requestPasswordRecovery` TU, `checkPasswordRecoveryCode` ··, `recoverPassword` T·, `resetPassword` TU, `cancelPasswordReset` TU, `getPasskeyParameters` TU, `addLoginPasskey` TU, `getLoginPasskeys` TU, `removeLoginPasskey` TU, `hideSuggestedAction` TU, `getLoginUrlInfo` TU, `getLoginUrl` TU, `getOauthLinkInfo` ·U, `checkOauthRequestMatchCode` ·U, `acceptOauthRequest` ·U, `declineOauthRequest` ·U, `reportPhoneNumberCodeMissing` ··, `resendPhoneNumberCode` T·, `confirmSession` ·U, `getSupportUser` TU, `setNetworkType` TU, `acceptTermsOfService` ·U, `getCountryCode` TU |
| Мини-приложения | 16 | `shareUsersWithBot` ·U, `getPreparedInlineMessage` ·U, `getPreparedKeyboardButton` ··, `getGrossingWebAppBots` ·U, `searchWebApp` ·U, `getWebAppPlaceholder` TU, `getWebAppLinkUrl` ·U, `getMainWebApp` ·U, `getWebAppUrl` ·U, `getGuardBotWebAppUrl` ·U, `sendWebAppData` ·U, `openWebApp` ·U, `closeWebApp` ·U, `checkWebAppFileDownload` ··, `getAttachmentMenuBot` ·U, `toggleBotIsAddedToAttachmentMenu` ·U |
| Подарки | 32 | `getGiftChatThemes` ·U, `getUpgradedGiftEmojiStatuses` ·U, `setUpgradedGiftColors` ·U, `setGiftSettings` ·U, `canSendGift` ·U, `setPinnedGifts` ·U, `toggleChatGiftNotifications` ··, `getGiftUpgradePreview` ·U, `getUpgradedGiftVariants` ·U, `upgradeGift` ·U, `buyGiftUpgrade` ·U, `craftGift` ·U, `transferGift` ·U, `dropGiftOriginalDetails` ·U, `sendResoldGift` ·U, `sendGiftPurchaseOffer` ·U, `processGiftPurchaseOffer` ·U, `getReceivedGift` ·U, `getGiftsForCrafting` ·U, `getUpgradedGift` ·U, `getUpgradedGiftValueInfo` ·U, `getUpgradedGiftsPromotionalAnimation` ··, `setGiftResalePrice` ·U, `searchGiftsForResale` ·U, `getGiftCollections` ·U, `createGiftCollection` ·U, `reorderGiftCollections` ·U, `deleteGiftCollection` ·U, `setGiftCollectionName` ·U, `addGiftCollectionGifts` ·U, `removeGiftCollectionGifts` ·U, `reorderGiftCollectionGifts` ·U |
| Истории | 32 | `searchPublicStoriesByTag` ··, `searchPublicStoriesByLocation` ··, `searchPublicStoriesByVenue` ··, `getChatsToPostStories` ·U, `startLiveStory` ··, `editStoryCover` ··, `getStoryNotificationSettingsExceptions` ··, `setChatPinnedStories` ·U, `getStoryAvailableReactions` ·U, `getChatStoryInteractions` ··, `reportStory` ·U, `getStoryPublicForwards` ··, `getChatStoryAlbums` ·U, `getStoryAlbumStories` ·U, `createStoryAlbum` ·U, `reorderStoryAlbums` ·U, `deleteStoryAlbum` ·U, `setStoryAlbumName` ·U, `addStoryAlbumStories` ·U, `removeStoryAlbumStories` ·U, `reorderStoryAlbumStories` ·U, `getLiveStoryRtmpUrl` ··, `replaceLiveStoryRtmpUrl` ··, `joinLiveStory` ·U, `getLiveStoryStreamer` ·U, `getLiveStoryAvailableMessageSenders` ·U, `setLiveStoryMessageSender` ·U, `addPendingLiveStoryReaction` ·U, `commitPendingLiveStoryReactions` ·U, `removePendingLiveStoryReactions` ·U, `getLiveStoryTopDonors` ·U, `getStoryStatistics` ·· |
| Звонки и видеочаты | 23 | `deleteAllCallMessages` T·, `getVideoChatAvailableParticipants` ·U, `setVideoChatDefaultParticipant` ·U, `createGroupCall` ·U, `replaceVideoChatRtmpUrl` ·U, `toggleVideoChatEnabledStartNotification` ·U, `startGroupCallScreenSharing` ·U, `toggleGroupCallScreenSharingIsPaused` ·U, `endGroupCallScreenSharing` ·U, `toggleVideoChatMuteNewParticipants` ·U, `toggleGroupCallAreMessagesAllowed` ·U, `sendGroupCallMessage` ·U, `deleteGroupCallMessages` ·U, `deleteGroupCallMessagesBySender` ·U, `banGroupCallParticipants` ··, `revokeGroupCallInviteLink` ·U, `startGroupCallRecording` ·U, `endGroupCallRecording` ·U, `toggleGroupCallIsMyVideoPaused` ··, `toggleGroupCallIsMyVideoEnabled` ·U, `setGroupCallPaidMessageStarCount` ··, `getGroupCallStreams` ·U, `getGroupCallStreamSegment` ·U |
| Личные сообщения каналов | 11 | `loadDirectMessagesChatTopics` ·U, `getDirectMessagesChatTopic` ·U, `getDirectMessagesChatTopicHistory` ·U, `getDirectMessagesChatTopicMessageByDate` ··, `deleteDirectMessagesChatTopicHistory` ·U, `deleteDirectMessagesChatTopicMessagesByDate` ··, `setDirectMessagesChatTopicIsMarkedAsUnread` ··, `unpinAllDirectMessagesChatTopicMessages` ·U, `readAllDirectMessagesChatTopicReactions` ·U, `toggleDirectMessagesChatTopicCanSendUnpaidMessages` ··, `setChatDirectMessagesGroup` ·U |
| Избранное | 8 | `getSavedMessagesTopicMessageByDate` ··, `deleteSavedMessagesTopicHistory` ·U, `deleteSavedMessagesTopicMessagesByDate` ··, `toggleSavedMessagesTopicIsPinned` ·U, `setPinnedSavedMessagesTopics` ··, `searchSavedMessages` ·U, `getSavedMessagesTags` ·U, `setSavedMessagesTagLabel` ·U |
| Темы форума | 7 | `getForumTopic` ·U, `getForumTopicLink` ·U, `setPinnedForumTopics` ·U, `readAllForumTopicMentions` ·U, `readAllForumTopicReactions` ·U, `readAllForumTopicPollVotes` ·U, `unpinAllForumTopicMessages` ·U |
| Быстрые ответы | 5 | `reorderQuickReplyShortcuts` ·U, `addQuickReplyShortcutInlineQueryResultMessage` ·U, `addQuickReplyShortcutMessageAlbum` ·U, `readdQuickReplyShortcutMessages` ··, `editQuickReplyMessage` ·U |
| Стикеры, эмодзи, хэштеги | 28 | `getSearchedForTags` ··, `removeSearchedForTag` ··, `clearSearchedForTags` ··, `getCustomEmojiReactionAnimations` TU, `clickAnimatedEmojiMessage` ·U, `setChatEmojiStatus` ·U, `clearRecentEmojiStatuses` T·, `getThemedChatEmojiStatuses` ·U, `getDefaultChatEmojiStatuses` ·U, `getDisallowedChatEmojiStatuses` ·U, `getStickerOutlineSvgPath` ·U, `getStickers` TU, `getGreetingStickers` ·U, `getPremiumStickers` ·U, `getAttachedStickerSets` ·U, `searchInstalledStickerSets` TU, `viewTrendingStickerSets` T·, `clearRecentStickers` TU, `addFavoriteSticker` TU, `getKeywordEmojis` ··, `getEmojiCategories` TU, `getAnimatedEmoji` TU, `getDefaultChatPhotoCustomEmojiStickers` ·U, `getDefaultProfilePhotoCustomEmojiStickers` ··, `getDefaultBackgroundCustomEmojiStickers` ·U, `removeRecentHashtag` TU, `setSupergroupStickerSet` ·U, `setSupergroupCustomEmojiStickerSet` ·U |
| Опросы и чек-листы | 9 | `getPollOptionProperties` ·U, `editMessageChecklist` ·U, `addPollOption` ·U, `deletePollOption` ·U, `getPollVoters` TU, `getPollVoteStatistics` ··, `stopPoll` TU, `addChecklistTasks` ·U, `readAllChatPollVotes` ·U |
| Реакции | 9 | `clearRecentReactions` T·, `deleteAllRecentMessageReactionsFromSender` ·U, `deleteMessageReactionsFromSender` ·U, `getChatAvailablePaidMessageReactionSenders` ·U, `removePendingPaidMessageReactions` ·U, `setPaidMessageReactionType` ·U, `getMessageEffect` ·U, `setChatAvailableReactions` TU, `reportMessageReactions` ·U |
| Список чатов и папки | 18 | `getTopChats` TU, `removeTopChat` TU, `searchRecentlyFoundChats` ·U, `removeRecentlyFoundChat` TU, `getRecentlyOpenedChats` ··, `getChatListsToAddChat` ·U, `getChatFolderChatsToLeave` TU, `getChatFolderChatCount` ··, `toggleChatFolderTags` ·U, `getChatFolderDefaultIconName` TU, `editChatFolderInviteLink` TU, `getChatFolderNewChats` T·, `processChatFolderNewChats` TU, `getArchiveChatListSettings` TU, `setArchiveChatListSettings` TU, `clearAllDraftMessages` TU, `setPinnedChats` TU, `readChatList` ·U |
| Уведомления | 8 | `removeNotification` TU, `removeNotificationGroup` TU, `toggleChatDefaultDisableNotification` TU, `getSavedNotificationSound` ·U, `addSavedNotificationSound` ·U, `removeSavedNotificationSound` ··, `getScopeNotificationSettings` TU, `resetAllNotificationSettings` TU |
| Файлы | 9 | `getFile` TU, `getRemoteFile` TU, `getFileDownloadedPrefixSize` T·, `getSuggestedFileName` TU, `deleteFile` TU, `getStorageStatisticsFast` TU, `getAutoDownloadSettingsPresets` ·U, `setAutoDownloadSettings` ··, `getMapThumbnailFile` TU |
| Управление чатом | 45 | `getCreatedPublicChats` TU, `checkCreatedPublicChatsLimit` ··, `getSuitableDiscussionChats` TU, `getInactiveSupergroupChats` ·U, `deleteChatMessagesBySender` TU, `deleteChatMessagesByDate` ··, `createBasicGroupChat` TU, `createSupergroupChat` TU, `createSecretChat` ·U, `upgradeBasicGroupChatToSupergroupChat` TU, `toggleChatHasProtectedContent` TU, `processChatHasProtectedContentDisableRequest` ·U, `setChatDiscussionGroup` TU, `setChatLocation` ··, `unpinAllChatMessages` TU, `banChatMember` ·U, `canTransferOwnership` TU, `transferChatOwnership` TU, `getChatAdministrators` TU, `getChatBoostLevelFeatures` ··, `getChatBoostFeatures` ·U, `getChatBoostLink` ··, `getChatBoosts` ·U, `createChatSubscriptionInviteLink` ·U, `editChatSubscriptionInviteLink` ·U, `getChatInviteLink` T·, `getChatInviteLinkCounts` TU, `getChatInviteLinkMembers` TU, `processChatJoinRequests` ··, `toggleSupergroupUsernameIsActive` T·, `disableAllSupergroupUsernames` ··, `reorderSupergroupActiveUsernames` TU, `setSupergroupUnrestrictBoostCount` ·U, `setSupergroupMainProfileTab` ·U, `toggleSupergroupJoinToSendMessages` ·U, `toggleSupergroupJoinByRequest` TU, `toggleSupergroupCanHaveSponsoredMessages` ·U, `toggleSupergroupHasAutomaticTranslation` ·U, `toggleSupergroupHasHiddenMembers` TU, `toggleSupergroupHasAggressiveAntiSpamEnabled` TU, `toggleSupergroupIsBroadcastGroup` TU, `reportSupergroupAntiSpamFalsePositive` TU, `getChatStatistics` TU, `getMessageStatistics` TU, `getStatisticalGraph` TU |
| Оформление чата | 9 | `setChatAccentColor` ·U, `setChatProfileAccentColor` ·U, `setChatBackground` ·U, `deleteChatBackground` ·U, `setChatTheme` ·U, `getBackgroundUrl` TU, `searchBackground` TU, `removeInstalledBackground` ·U, `resetInstalledBackgrounds` ·U |
| Профиль и приватность | 28 | `getSuitablePersonalChats` ·U, `hideContactCloseBirthdays` ·U, `setCloseFriends` ·U, `getCloseFriends` ·U, `setUserPersonalProfilePhoto` ·U, `setUserNote` ·U, `suggestUserProfilePhoto` ·U, `suggestUserBirthdate` ·U, `getUserProfileAudios` ·U, `isProfileAudio` ·U, `addProfileAudio` ·U, `setProfileAudioPosition` ·U, `removeProfileAudio` ·U, `deleteProfilePhoto` TU, `toggleUsernameIsActive` TU, `reorderActiveUsernames` TU, `setMainProfileTab` ·U, `setPersonalChat` ·U, `getUserLink` ·U, `getSavedOrderInfo` ··, `deleteSavedOrderInfo` TU, `deleteSavedCredentials` TU, `allowUnpaidMessagesFromUser` ·U, `setChatPaidMessageStarCount` ·U, `canSendMessageToUser` TU, `setDefaultMessageAutoDeleteTime` ·U, `getDefaultMessageAutoDeleteTime` ·U, `getBankCardInfo` TU |
| Поиск и навигация | 16 | `getRecommendedChats` ·U, `getChatSimilarChats` TU, `getChatSimilarChatCount` TU, `openChatSimilarChat` TU, `getBotSimilarBots` TU, `getBotSimilarBotCount` TU, `openBotSimilarBot` TU, `searchSecretMessages` TU, `searchOutgoingDocumentMessages` ··, `getPublicPostSearchLimits` ·U, `searchPublicMessagesByTag` ··, `searchChatRecentLocationMessages` T·, `getChatSparseMessagePositions` ·U, `getChatMessageCalendar` ·U, `getChatMessagePosition` ·U, `searchQuote` ·U |
| Сообщения | 22 | `getRepliedMessage` TU, `getChatPinnedMessage` ·U, `getMessages` TU, `getMessageAuthor` ·U, `clickChatSponsoredMessage` TU, `reportChatSponsoredMessage` ·U, `translateText` TU, `recognizeSpeech` ·U, `rateSpeechRecognition` ··, `getChatAvailableMessageSenders` TU, `setChatMessageSender` TU, `sendEphemeralMessage` ·U, `editMessageLiveLocation` T·, `editMessageMedia` TU, `setMessageFactCheck` ·U, `listenToAudio` ··, `approveSuggestedPost` ·U, `declineSuggestedPost` ·U, `blockMessageSenderFromReplies` ··, `toggleHasSponsoredMessagesEnabled` ·U, `removeChatActionBar` TU, `getMessagePublicForwards` TU |
| Прочее | 10 | `toggleChatIsTranslatable` ·U, `getChatOwnerAfterLeaving` ··, `getRecentInlineBots` T·, `confirmBusinessConnectedBot` ·U, `toggleBusinessConnectedBotChatIsPaused` ·U, `removeBusinessConnectedBotFromChat` ·U, `reportChatPhoto` T·, `getCountry` ··, `getPhoneNumberInfo` ··, `pingProxy` TU |

### Отброшенные обновления (76)

`U` — обрабатывает Unigram. TGX перечисляет все обновления, поэтому не показан.

`updateActiveEmojiReactions` U, `updateActiveGiftAuctions`, `updateActiveLiveLocationMessages`, `updateActiveNotifications` U, `updateAgeVerificationParameters` U, `updateAnimatedEmojiMessageClicked` U, `updateAnimationSearchParameters` U, `updateApplicationRecaptchaVerificationRequired`, `updateApplicationVerificationRequired`, `updateAttachmentMenuBots` U, `updateAutosaveSettings`, `updateAvailableMessageEffects` U, `updateChatAccentColors` U, `updateChatActionBar` U, `updateChatAddedToList` U, `updateChatBackground` U, `updateChatBusinessBotManageBar` U, `updateChatDefaultDisableNotification` U, `updateChatEmojiStatus` U, `updateChatHasProtectedContent` U, `updateChatIsTranslatable` U, `updateChatJoinResult` U, `updateChatMessageAutoDeleteTime` U, `updateChatMessageSender` U, `updateChatOnlineMemberCount` U, `updateChatPendingJoinRequests` U, `updateChatRemovedFromList` U, `updateChatRevenueAmount` U, `updateChatTheme` U, `updateChatUnreadPollVoteCount` U, `updateCommunity` U, `updateContactCloseBirthdays` U, `updateDefaultPaidReactionType` U, `updateDiceEmojis` U, `updateDirectMessagesChatTopic` U, `updateEmojiChatThemes` U, `updateFavoriteStickers` U, `updateFileGenerationStart` U, `updateFileGenerationStop` U, `updateFreezeState` U, `updateGiftAuctionState`, `updateGramRevenueStatus` U, `updateHavePendingNotifications` U, `updateInstalledStickerSets` U, `updateLanguagePackStrings` U, `updateMessageContainsUnreadPollVotes` U, `updateMessageFactCheck` U, `updateMessageLiveLocationViewed`, `updateMessageSendAcknowledged`, `updateMessageSuggestedPostInfo` U, `updateNewOauthRequest` U, `updateNotification` U, `updateOption` U, `updateOwnedGramCount` U, `updatePendingMessage` U, `updateRecentStickers` U, `updateSavedAnimations` U, `updateSavedMessagesTags` U, `updateSavedNotificationSounds` U, `updateServiceNotification` U, `updateSpeechRecognitionTrial` U, `updateSpeedLimitNotification` U, `updateStakeDiceState` U, `updateStarRevenueStatus` U, `updateStickerSet` U, `updateSuggestedActions` U, `updateTermsOfService` U, `updateTextCompositionStyles` U, `updateTopicMessageCount` U, `updateTrendingStickerSets` U, `updateTrustedMiniAppBots`, `updateUnconfirmedSession` U, `updateUserPrivacySettingRules` U, `updateVideoPublished`, `updateWebAppMessageSent` U, `updateWebBrowserSettings`

## Приложение Б. Неприменимые функции (281)

<details>
<summary>Только для ботов — 68</summary>

`getCallbackQueryMessage`, `deleteEphemeralMessage`, `editMessageReplyMarkup`, `editInlineMessageText`, `editInlineMessageLiveLocation`, `editInlineMessageMedia`, `editInlineMessageCaption`, `editInlineMessageReplyMarkup`, `editEphemeralMessage`, `sendBusinessMessage`, `sendBusinessMessageAlbum`, `editBusinessMessageText`, `editBusinessMessageLiveLocation`, `editBusinessMessageChecklist`, `editBusinessMessageMedia`, `editBusinessMessageCaption`, `editBusinessMessageReplyMarkup`, `stopBusinessPoll`, `setBusinessMessageIsPinned`, `readBusinessMessage`, `deleteBusinessMessages`, `editBusinessStory`, `deleteBusinessStory`, `setBusinessAccountName`, `setBusinessAccountBio`, `setBusinessAccountProfilePhoto`, `setBusinessAccountUsername`, `setBusinessAccountGiftSettings`, `getBusinessAccountStarAmount`, `transferBusinessAccountStars`, `setMessageReactions`, `getBusinessConnection`, `answerInlineQuery`, `answerGuestQuery`, `savePreparedInlineMessage`, `savePreparedKeyboardButton`, `answerWebAppQuery`, `answerChatJoinRequestQuery`, `answerCallbackQuery`, `answerShippingQuery`, `answerPreCheckoutQuery`, `setGameScore`, `setInlineGameScore`, `getGameHighScores`, `getInlineGameHighScores`, `sendTextMessageDraft`, `sendRichMessageDraft`, `getUserChatBoosts`, `setUserEmojiStatus`, `getPersonalChatHistory`, `setCommands`, `deleteCommands`, `getCommands`, `setMenuButton`, `getMenuButton`, `setDefaultGroupAdministratorRights`, `setDefaultChannelAdministratorRights`, `getManagedBotToken`, `getManagedBotAccessSettings`, `setManagedBotAccessSettings`, `createInvoiceLink`, `refundStarPayment`, `setPassportElementErrors`, `setBotUpdatesStatus`, `giftPremiumWithStars`, `editUserStarSubscription`, `sendCustomRequest`, `answerCustomQuery`

</details>

<details>
<summary>Служебные и отладочные — 65</summary>

`getAuthorizationState`, `getCurrentState`, `setDatabaseEncryptionKey`, `getSecretChat`, `getMessageLocally`, `getMessageEmbeddingCode`, `addLocalMessage`, `getTextEntities`, `parseTextEntities`, `getMarkdownText`, `getCountryFlagEmoji`, `getFileMimeType`, `getFileExtension`, `cleanFileName`, `getLanguagePackString`, `getJsonValue`, `getJsonString`, `getThemeParametersJsonString`, `sendMessageViewMetrics`, `getLinkWebBrowserType`, `setChatClientData`, `preliminaryUploadFile`, `cancelPreliminaryUploadFile`, `writeGeneratedFilePart`, `setFileGenerationProgress`, `finishFileGeneration`, `readFilePart`, `getMessageFileType`, `getMessageImportConfirmationText`, `importMessages`, `getAllStickerEmojis`, `getStickerSetName`, `addRecentSticker`, `getStickerEmojis`, `getEmojiSuggestionsUrl`, `getLanguagePackInfo`, `getLanguagePackStrings`, `synchronizeLanguagePack`, `addCustomServerLanguagePack`, `setCustomLanguagePack`, `editCustomLanguagePackInfo`, `setCustomLanguagePackString`, `deleteLanguagePack`, `getRecentlyVisitedTMeUrls`, `getDatabaseStatistics`, `addNetworkStatistics`, `changeWebBrowserSettings`, `addWebBrowserSettingsException`, `removeWebBrowserSettingsException`, `removeAllWebBrowserSettingsExceptions`, `searchStringsByPrefix`, `getPhoneNumberInfoSync`, `getApplicationConfig`, `saveApplicationLogEvent`, `getApplicationDownloadLink`, `setLogStream`, `getLogStream`, `getLogVerbosityLevel`, `getLogTags`, `setLogTagVerbosityLevel`, `getLogTagVerbosityLevel`, `addLogMessage`, `getUserSupportInfo`, `setUserSupportInfo`, `getSupportName`

</details>

<details>
<summary>Доходы, партнёрские программы, TON, аукционы, реклама в видео — 38</summary>

`getDirectMessagesChatTopicRevenue`, `getSearchSponsoredChats`, `viewSponsoredChat`, `openSponsoredChat`, `reportSponsoredChat`, `getVideoMessageAdvertisements`, `viewVideoMessageAdvertisement`, `clickVideoMessageAdvertisement`, `reportVideoMessageAdvertisement`, `getStakeDiceState`, `getCurrentWeather`, `addOffer`, `getGiftAuctionState`, `getGiftAuctionAcquiredGifts`, `openGiftAuction`, `closeGiftAuction`, `placeGiftAuctionBid`, `increaseGiftAuctionBid`, `getUpgradedGiftWithdrawalUrl`, `getPaidMessageRevenue`, `getChatRevenueStatistics`, `getChatRevenueWithdrawalUrl`, `getChatRevenueTransactions`, `getTonTransactions`, `getStarRevenueStatistics`, `getStarWithdrawalUrl`, `getStarAdAccountUrl`, `getGramRevenueStatistics`, `getGramWithdrawalUrl`, `setChatAffiliateProgram`, `searchChatAffiliateProgram`, `searchAffiliatePrograms`, `connectAffiliateProgram`, `disconnectAffiliateProgram`, `getConnectedAffiliateProgram`, `getConnectedAffiliatePrograms`, `getBusinessFeatures`, `getCollectibleItemInfo`

</details>

<details>
<summary>Владельцам ботов — 25</summary>

`shareChatWithBot`, `toggleBotCanManageEmojiStatus`, `getOwnedBots`, `canBotSendMessages`, `allowBotToSendMessages`, `sendWebAppCustomRequest`, `getBotMediaPreviews`, `getBotMediaPreviewInfo`, `addBotMediaPreview`, `editBotMediaPreview`, `reorderBotMediaPreviews`, `deleteBotMediaPreviews`, `checkBotUsername`, `createBot`, `setBotName`, `getBotName`, `setBotProfilePhoto`, `toggleBotUsernameIsActive`, `reorderBotActiveUsernames`, `setBotInfoDescription`, `getBotInfoDescription`, `setBotInfoShortDescription`, `getBotInfoShortDescription`, `setMessageSenderBotVerification`, `removeMessageSenderBotVerification`

</details>

<details>
<summary>Авторам наборов стикеров — 16</summary>

`uploadStickerFile`, `getSuggestedStickerSetName`, `checkStickerSetName`, `createNewStickerSet`, `addStickerToSet`, `replaceStickerInSet`, `setStickerSetThumbnail`, `setCustomEmojiStickerSetThumbnail`, `setStickerSetTitle`, `deleteStickerSet`, `setStickerPositionInSet`, `removeStickerFromSet`, `setStickerEmojis`, `setStickerKeywords`, `setStickerMaskPosition`, `getOwnedStickerSets`

</details>

<details>
<summary>ИИ-составление текста и «богатые» сообщения — 16</summary>

`getFullRichMessage`, `createTextCompositionStyle`, `editTextCompositionStyle`, `deleteTextCompositionStyle`, `searchTextCompositionStyle`, `getTextCompositionStyleExample`, `addTextCompositionStyle`, `removeTextCompositionStyle`, `translateRichMessage`, `translateMessageRichMessage`, `summarizeMessage`, `composeTextWithAi`, `composeRichMessageWithAi`, `createRichMessageWithAi`, `fixTextWithAi`, `fixRichMessageWithAi`

</details>

<details>
<summary>Покупки через магазины приложений — 15</summary>

`checkAuthenticationPremiumPurchase`, `setAuthenticationPremiumPurchaseTransaction`, `getPremiumStickerExamples`, `getPremiumInfoSticker`, `viewPremiumFeature`, `clickPremiumSubscriptionButton`, `getPremiumGiftPaymentOptions`, `getPremiumGiveawayPaymentOptions`, `launchPrepaidGiveaway`, `getStarGiftPaymentOptions`, `getStarGiveawayPaymentOptions`, `canPurchaseFromStore`, `assignStoreTransaction`, `editStarSubscription`, `reuseStarSubscription`

</details>

<details>
<summary>Мобильное — 15</summary>

`checkAuthenticationWebToken`, `sendAuthenticationFirebaseSms`, `checkAuthenticationBotToken`, `setApplicationVerificationToken`, `getImportedContactCount`, `changeImportedContacts`, `clearImportedContacts`, `sendPhoneNumberFirebaseSms`, `registerDevice`, `processPushNotification`, `getPushReceiverId`, `getAutosaveSettings`, `setAutosaveSettings`, `clearAutosaveSettingsExceptions`, `setAlarm`

</details>

<details>
<summary>test* — 12</summary>

`testCallEmpty`, `testCallString`, `testCallBytes`, `testCallVectorInt`, `testCallVectorIntObject`, `testCallVectorString`, `testCallVectorStringObject`, `testSquareInt`, `testNetwork`, `testGetDifference`, `testUseUpdate`, `testReturnError`

</details>

<details>
<summary>Telegram Passport — 11</summary>

`getPassportElement`, `getAllPassportElements`, `setPassportElement`, `deletePassportElement`, `getPreferredCountryLanguage`, `sendEmailAddressVerificationCode`, `resendEmailAddressVerificationCode`, `checkEmailAddressVerificationCode`, `getPassportAuthorizationForm`, `getPassportAuthorizationFormAvailableElements`, `sendPassportAuthorizationForm`

</details>
