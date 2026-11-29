// @spec DOCS-ARCH-002, DOCS-ARCH-004, DOCS-ARCH-007, DOCS-ARCH-010, DOCS-ARCH-011, DOCS-ARCH-012, DOCS-ARCH-013
// Dynamic route loader: the pages come from docs/.vitepress/design-excerpts.mjs, read at build time and never written to disk.
import { defaultRepoRoot, routePaths } from '../../../.vitepress/design-excerpts.mjs';

export default {
  paths() {
    return routePaths(defaultRepoRoot(), 'segments', 'segment');
  },
};
