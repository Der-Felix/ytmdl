-- Account label of a media session.
--
-- A session only had a name, so with several logged-in sessions nobody could
-- tell which Google account a session belongs to. account is a free-text
-- label the administrator supplies (usually the account's e-mail address),
-- typed in or taken from a "# YTMDL-Account: ..." comment line of the
-- uploaded cookie file. The server never verifies it and never asks Google.
-- It is personal data: shown to administrators only, never logged.
--
-- Adding a column with a constant default rewrites no row; existing sessions
-- get an empty label.
ALTER TABLE media_sessions
 ADD COLUMN account text NOT NULL DEFAULT '',
 ADD CONSTRAINT media_sessions_account_check CHECK (char_length(account) <= 254);
