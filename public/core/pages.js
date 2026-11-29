import { createApiClient } from './api.js';
import { createDialogs } from '../components/dialogs.js';

// A page owns its state. Only session and navigation fields are shared.
export function registerPages(definitions, dependencies) {
  const pages = new Map();
  for (const definition of definitions) {
    if (pages.has(definition.id)) throw new Error('页面名称重复');
    const state = { ...definition.initial };
    for (const key of Object.keys(dependencies.session)) Object.defineProperty(state, key, {
      get: () => dependencies.session[key], set: value => { dependencies.session[key] = value; }
    });
    pages.set(definition.id, { ...definition, state,
      async mount(container, scope) {
        const api = createApiClient({ signal: () => scope.signal });
        const post = (url, body) => api(url, { method: 'POST', body: body instanceof FormData ? body : JSON.stringify(body) });
        const guarded = fn => (...args) => { if (!scope.signal.aborted) return fn(...args); };
        const deps = { ...dependencies, state, scope, api, post,
          filesState: dependencies.getFilesState(),
          render: guarded(dependencies.render), loadView: guarded(dependencies.loadView),
          toast: guarded(dependencies.toast), loadSystem: client => dependencies.loadSystem(client || api) };
        Object.assign(deps, createDialogs(deps));
        scope.onDispose(() => { if (dependencies.dialog.open) dependencies.dialog.close(); });
        await definition.build(deps)(container);
      }
    });
  }
  return pages;
}
