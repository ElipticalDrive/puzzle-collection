// Puzzle generation, off the main thread. One job at a time; the page
// cancels by terminating the worker and starting a fresh one.

import { loadEngine } from './engine.js';

const engine = loadEngine();

self.onmessage = async (event) => {
  const { job, id, params, seed } = event.data;
  try {
    const desc = (await engine).generate(id, params, seed);
    self.postMessage({ job, desc }, [desc.buffer]);
  } catch (err) {
    // A trap (out of memory, say) leaves the instance unusable; the page
    // replaces this worker after any error.
    const message = err instanceof WebAssembly.RuntimeError
      ? 'the generator ran out of memory or crashed; try a smaller puzzle'
      : String(err && err.message ? err.message : err);
    self.postMessage({ job, error: message });
  }
};
