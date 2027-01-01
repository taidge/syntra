// Glory positions each box in page percentages. Match the host font to its
// advance without changing the PDF pixels or the browser's native selection.
function fitPdfText(sheet) {
  const layer = sheet.querySelector('.textLayer');
  if (!layer) return;
  const width = layer.clientWidth, height = layer.clientHeight;
  if (!width || !height) return;
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = '16px sans-serif';
  for (const box of layer.querySelectorAll('.pdf-text-box')) {
    const line = box.querySelector('.pdf-text-run');
    if (!line) continue;
    const angle = Number([...line.classList].find(c => c.startsWith('angle-'))?.slice(6) || 0);
    const sx = parseFloat(box.style.width) * width / 100 / (ctx.measureText(line.textContent).width || 1);
    const sy = parseFloat(box.style.height) * height / 1600;
    line.style.transform = `rotate(${angle}rad) scale(${sx},${sy}) translateY(-80%)`;
  }
}
