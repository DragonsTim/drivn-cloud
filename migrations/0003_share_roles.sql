-- 1 = editors can add, rename, move and trash items inside the shared folder and edit documents.
ALTER TABLE user_shares ADD COLUMN can_edit INTEGER NOT NULL DEFAULT 0;
