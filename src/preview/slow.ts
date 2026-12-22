/**
 * Answers every promise of a fixture `ms` later, nested sources included, so that each first load
 * shows. A list or a plain value passes as it is.
 */
export function slow<T extends object>(source: T, ms: number): T {
  if (!ms) return source;
  const wrapped = new Map<PropertyKey, unknown>();
  return new Proxy(source, {
    get(target, key) {
      const value: unknown = Reflect.get(target, key);
      if (typeof value === "function") {
        if (!wrapped.has(key))
          wrapped.set(key, (...args: unknown[]) => {
            const answer: unknown = Reflect.apply(value, target, args);
            if (!(answer instanceof Promise)) return answer;
            return new Promise((resolve) => setTimeout(resolve, ms)).then(() => answer);
          });
        return wrapped.get(key);
      }
      if (typeof value !== "object" || value === null || Array.isArray(value)) return value;
      if (!wrapped.has(key)) wrapped.set(key, slow(value, ms));
      return wrapped.get(key);
    },
  });
}
