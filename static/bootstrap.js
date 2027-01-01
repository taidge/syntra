// Keep stage boundaries on the same clock as browser resource timings.
let stage;
function enter(name) {
    stage = name;
    performance.mark('syntra:' + name);
}
try {
    if (typeof WebAssembly === 'undefined') {
        enter('WebAssembly support');
        throw new Error('WebAssembly API unavailable');
    }
    enter('module import');
    const { default: init, start } = await import('/assets/syntra_frontend.js');
    enter('WASM request');
    const response = await fetch('/assets/syntra_frontend_bg.wasm');
    if (!response.ok) throw new Error('HTTP ' + response.status);
    enter('WASM initialization');
    await init({ module_or_path: response });
    enter('application launch');
    start();
    enter('stylesheet setup');
    // Glory installs its host reset during launch. Keep that reset below Office's
    // stylesheet so semantic headings retain their original sizes and spacing.
    const baseStyle = document.querySelector('style[data-gly-base="v1"]');
    if (baseStyle) {
        baseStyle.textContent = `@layer glory-base { ${baseStyle.textContent} }`;
    }
    performance.mark('syntra:started');
} catch (error) {
    performance.mark('syntra:failed', {detail: error instanceof Error ? error.name : typeof error});
    console.error(`Syntra Office failed during ${stage}: ${String(error)}`, error);
    const root = document.getElementById('main');
    root.dataset.startupFailure = stage;
    const unavailable = stage === 'WASM initialization' && error?.name === 'Error'
        && error.message === 'no WebAssembly compiler available';
    if (stage === 'WebAssembly support') {
        root.dataset.startupReason = 'api-unavailable';
        root.textContent = 'Syntra Office requires WebAssembly. Enable WebAssembly or use another browser.';
    } else if (unavailable) {
        root.dataset.startupReason = 'compiler-unavailable';
        // Capture the same realm immediately, before a pending download or
        // teardown can change the conditions. Never retry the app module.
        let detail = 'compiled';
        try {
            new WebAssembly.Module(Uint8Array.of(0,97,115,109,1,0,0,0));
        } catch (probeError) {
            detail = String(probeError);
        }
        performance.mark('syntra:compiler probe', {detail});
        root.textContent = detail === 'compiled'
            ? 'The browser could not compile Syntra Office. Reload the page or try another browser.'
            : 'The WebAssembly compiler is unavailable. Check your browser settings or try another browser.';
    } else {
        root.textContent = 'Unable to load Syntra Office. Please reload the page.';
    }
    root.setAttribute('role', 'alert');
}
