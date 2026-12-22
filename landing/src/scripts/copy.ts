for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
  button.addEventListener("click", async () => {
    let label = "Copied";
    try {
      await navigator.clipboard.writeText(button.dataset.copy!);
    } catch {
      label = "Select and copy";
    }
    button.textContent = label;
    setTimeout(() => (button.textContent = "Copy"), 1800);
  });
}
