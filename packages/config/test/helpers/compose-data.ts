/**
 * The data folder in the Compose files (deployment DEPLOY-COMPOSE-047): every bind source under it begins
 * `${COHOST_DATA_DIR:?<message>}`. A test that reads mounts reads the file through `composeText`, which writes that prefix as
 * `$DATA`, so a short-syntax mount splits on its one colon and a source reads `$DATA/logs`.
 */

/** The prefix as the Compose files write it: the variable, required, with the message Compose prints when it is unset. */
export const DATA_PREFIX = /\$\{COHOST_DATA_DIR:\?([^}]*)\}/g;

/** `text` with each `${COHOST_DATA_DIR:?<message>}` written `$DATA`. */
export const composeText = (text: string): string => text.replace(DATA_PREFIX, "$$DATA");
