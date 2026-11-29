// Builds a synthetic PDF for the harness: `pages` Letter pages of text, one
// landscape page, and (with `image`) a 600 by 800 raw RGB picture on page 2,
// which takes the file past 1 MiB so the viewer reads it in ranges.

export function makePdf({ pages = 40, image = true } = {}) {
  const objects = [];
  const add = (body) => {
    objects.push(body);
    return objects.length;
  };
  const catalog = add(null);
  const tree = add(null);
  const font = add(
    Buffer.from("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
  );
  let picture = 0;
  if (image) {
    const w = 600;
    const h = 800;
    const px = Buffer.alloc(w * h * 3);
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const i = (y * w + x) * 3;
        px[i] = (x * 255) / w;
        px[i + 1] = (y * 255) / h;
        px[i + 2] = 160;
      }
    picture = add(
      Buffer.concat([
        Buffer.from(
          `<< /Type /XObject /Subtype /Image /Width ${w} /Height ${h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length ${px.length} >>\nstream\n`,
        ),
        px,
        Buffer.from("\nendstream"),
      ]),
    );
  }
  const kids = [];
  for (let n = 1; n <= pages; n++) {
    const landscape = n === 3;
    const [pw, ph] = landscape ? [792, 612] : [612, 792];
    let text = `BT /F1 28 Tf 72 ${ph - 96} Td (Page ${n} of ${pages}) Tj ET\n`;
    for (let line = 0; line < 20; line++)
      text += `BT /F1 12 Tf 72 ${ph - 150 - line * 18} Td (Line ${line + 1}: The quick brown fox jumps over the lazy dog.) Tj ET\n`;
    if (landscape) text += `BT /F1 16 Tf 72 72 Td (This page is landscape.) Tj ET\n`;
    if (picture && n === 2) text += "q 300 0 0 400 156 60 cm /Im1 Do Q\n";
    const content = add(
      Buffer.from(`<< /Length ${text.length} >>\nstream\n${text}endstream`),
    );
    const xobject = picture ? ` /XObject << /Im1 ${picture} 0 R >>` : "";
    kids.push(
      add(
        Buffer.from(
          `<< /Type /Page /Parent ${tree} 0 R /MediaBox [0 0 ${pw} ${ph}] /Resources << /Font << /F1 ${font} 0 R >>${xobject} >> /Contents ${content} 0 R >>`,
        ),
      ),
    );
  }
  objects[catalog - 1] = Buffer.from(`<< /Type /Catalog /Pages ${tree} 0 R >>`);
  objects[tree - 1] = Buffer.from(
    `<< /Type /Pages /Kids [${kids.map((k) => `${k} 0 R`).join(" ")}] /Count ${kids.length} >>`,
  );

  const parts = [Buffer.from("%PDF-1.7\n%\xe2\xe3\xcf\xd3\n", "latin1")];
  let offset = parts[0].length;
  const offsets = [];
  objects.forEach((body, i) => {
    offsets.push(offset);
    const chunk = Buffer.concat([
      Buffer.from(`${i + 1} 0 obj\n`),
      body,
      Buffer.from("\nendobj\n"),
    ]);
    parts.push(chunk);
    offset += chunk.length;
  });
  let xref = `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const o of offsets) xref += `${String(o).padStart(10, "0")} 00000 n \n`;
  xref += `trailer\n<< /Size ${objects.length + 1} /Root ${catalog} 0 R >>\nstartxref\n${offset}\n%%EOF\n`;
  parts.push(Buffer.from(xref));
  return Buffer.concat(parts);
}
