export function createPageHost() {
  let active, sequence = 0;
  return {
    begin() { active?.dispose(); const controller = new AbortController(), cleanups = []; const id = ++sequence;
      active = { id, signal: controller.signal, onDispose: work => cleanups.push(work),
        delay(ms) { return new Promise((resolve, reject) => {
          if (controller.signal.aborted) return reject(new DOMException('页面已关闭', 'AbortError'));
          const abort = () => { clearTimeout(timer); reject(new DOMException('页面已关闭', 'AbortError')); };
          const timer = setTimeout(() => { controller.signal.removeEventListener('abort', abort); resolve(); }, ms);
          controller.signal.addEventListener('abort', abort, { once: true });
        }); },
        dispose() { controller.abort(); for (const work of cleanups.splice(0).reverse()) work(); } };
      return active;
    },
    get current() { return active; },
    isCurrent: scope => scope === active && !scope.signal.aborted,
    dispose() { active?.dispose(); active = null; }
  };
}
