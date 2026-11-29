export function createApiClient({ signal = () => undefined } = {}) {
  return async (url, options = {}) => {
    const pageSignal = signal();
    const requestSignal = pageSignal && options.signal ? AbortSignal.any([pageSignal, options.signal]) : options.signal || pageSignal;
    const response = await fetch(url, { credentials: 'same-origin', ...options, signal: requestSignal,
      headers: { ...(options.body instanceof FormData ? {} : { 'Content-Type': 'application/json' }), ...options.headers } });
    requestSignal?.throwIfAborted();
    if (response.status === 204) return null;
    const data = await response.json().catch(() => ({}));
    requestSignal?.throwIfAborted();
    if (!response.ok) throw Object.assign(new Error(data.error || `请求失败 (${response.status})`), { status: response.status, retryAfter: response.headers.get('Retry-After') });
    return data;
  };
}
