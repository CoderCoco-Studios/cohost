/**
 * `@cohost/store`: the settings store's facade over the Rust crate (docs/intent/settings-store/). Imported only by `@cohost/control`,
 * for the unit runner, and by tests and the scripts under `scripts/dev/` (STORE-PKG-001). It holds no command-line entry point: every
 * operation the owner performs on the store is the app's (STORE-APP-001).
 */
export {
  openStore, restoreBackup, checkStore, moveDamagedAside, peekStore, listBackups, dailyBackup, sectionOf, splitSettings, assembleSettings, Store, SCHEMA_VERSION, PERSONALITY_MAX_BYTES,
  BUSY_TIMEOUT_MS, BUSY_RETRY_MS, SEED_FILES,
  type StoreOptions, type StoreChange, type WriteOptions, type WriteResult, type StoreProblem, type StorePeek, type BackupFile,
} from "./store.js";
export { StoreError, NEWER_MESSAGE, type StoreErrorKind, type StoreIssue } from "./errors.js";
export { keyFilePath, storeFile, storeDir, backupDir } from "./paths.js";
export { KEY_PREFIX, formatKey, parseKey, keyId } from "./keys.js";
export {
  BearerChecker, MIN_TOKEN_LENGTH, controlTokenRefusal, TOKEN_SCRYPT, EARS_LISTENER_LABEL, earsListenerKey, generateToken, makeVerifier, parseVerifier,
  type BearerResult, type TokenVerifier,
} from "./token.js";
export {
  exportStore, readExport, readParts, openSecrets, planChange, importPlan, importToStore, EXPORT_SCRYPT, MIN_PASSPHRASE_LENGTH,
  type ExportSecrets, type ImportPlan, type ImportParts, type ImportSummary,
} from "./codec.js";
export { applyPersonalityOutbox, type OutboxResult, type OutboxStore } from "./outbox.js";
export {
  writeProjections, projectionOf, projectedUnits, personalityUnits, expressionsUnits, projectionsDir, projectionDir, MODELS_PROJECTION, type ProjectionUnit,
} from "./project.js";
export { credentialsMessage, messageText, pocketToken, getsMessage, MAX_MESSAGE_BYTES, POCKET_TOKEN_PATH, type CredentialsMessage } from "./deliver.js";
