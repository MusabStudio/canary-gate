// Tiny progressive enhancement for Canary Gate. Every page works without JS.
(() => {
  const navLinks = document.querySelectorAll(".site-nav a.active");
  for (const link of navLinks) {
    link.setAttribute("aria-current", "page");
  }

  const copyButtons = document.querySelectorAll("[data-copy-url]");
  for (const button of copyButtons) {
    button.addEventListener("click", async () => {
      const relative = button.getAttribute("data-copy-url") || "/v1/report.md";
      const url = new URL(relative, window.location.origin).toString();
      const original = button.textContent;
      try {
        await navigator.clipboard.writeText(url);
        button.textContent = "Copied";
      } catch (_error) {
        window.prompt("Copy this URL", url);
        return;
      }
      window.setTimeout(() => {
        button.textContent = original;
      }, 1500);
    });
  }
})();
