//! Render self-contained static DrawingML images through the same bounded
//! bitmap path as photos. Do not pass active SVG content to HTML or PDF.
use super::*;
use resvg::{tiny_skia, usvg};
use usvg::roxmltree::{Document, ParsingOptions};

impl MediaImporter {
    pub(super) fn svg(
        &mut self,
        bytes: &[u8],
    ) -> Result<(&'static str, Vec<u8>, BitmapSize), String> {
        if bytes.len() > 512 * 1024 {
            return Err("Embedded SVG exceeds the vector size budget".into());
        }
        let xml = std::str::from_utf8(bytes).map_err(|_| "Invalid SVG text")?;
        let doc = Document::parse_with_options(
            xml,
            ParsingOptions {
                nodes_limit: 4096,
                ..Default::default()
            },
        )
        .map_err(|_| "Invalid or oversized SVG document")?;
        let root = doc.root_element();
        if !root.has_tag_name(("http://www.w3.org/2000/svg", "svg"))
            || !(root.has_attribute("viewBox")
                || (root.has_attribute("width") && root.has_attribute("height")))
        {
            return Err("SVG requires an intrinsic size or viewBox".into());
        }
        for node in doc.descendants().filter(|n| n.is_element()) {
            if node.ancestors().take(49).count() > 48
                || !matches!(
                    node.tag_name().name(),
                    "svg"
                        | "g"
                        | "defs"
                        | "title"
                        | "desc"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polyline"
                        | "polygon"
                        | "path"
                        | "linearGradient"
                        | "radialGradient"
                        | "stop"
                )
                || node
                    .attributes()
                    .any(|a| a.name() == "href" || a.name().starts_with("on"))
            {
                return Err("SVG outside the supported static shape subset".into());
            }
        }
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_xmltree(&doc, &options).map_err(|_| "Invalid SVG geometry")?;
        let size = tree.size();
        let w = size.width().round() as u32;
        let h = size.height().round() as u32;
        self.reserve_pixels(BitmapSize::check_dimensions(w, h)?)?;
        let scale = (self.max_side as f32 / size.width().max(size.height())).min(1.);
        let (rw, rh) = (
            (scale * size.width()).round().max(1.) as u32,
            (scale * size.height()).round().max(1.) as u32,
        );
        let mut pixels = tiny_skia::Pixmap::new(rw, rh).ok_or("Invalid SVG raster size")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(rw as f32 / size.width(), rh as f32 / size.height()),
            &mut pixels.as_mut(),
        );
        let image = image::RgbaImage::from_raw(rw, rh, pixels.take_demultiplied())
            .ok_or("Invalid SVG pixel data")?;
        self.encode(
            image::DynamicImage::ImageRgba8(image),
            BitmapSize::new(w, h, &[]),
            None,
        )
    }
}
