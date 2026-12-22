# Built-in text recognition: models

Used by `src/reader.rs`. Compiled by Kishan Tiwari <kishantiwari@iitkgp.ac.in>; the files themselves
are the work of the projects below, under the Apache License 2.0
(https://www.apache.org/licenses/LICENSE-2.0).

- `det.onnx`, `rec.onnx`, `characters.txt`: PP-OCRv6 tiny (text detection and recognition; the
  recognition one on Android, and for scale bars everywhere), and `rec-large.onnx`, `characters-large.txt`: PP-OCRv6 small
  (recognition of pages on computers: https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx). PaddleOCR,
  PaddlePaddle Authors: https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx and
  https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx. Unchanged; the character list is taken
  out of the recognition model's `inference.yml`, one character per line.
- `glyphless.ttf`: the invisible font of the hidden text layer, `pdf.ttf` of Tesseract OCR:
  https://github.com/tesseract-ocr/tesseract.
