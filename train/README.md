# Train my model

Hacker Dive keeps every task you teach it, and every chain that worked, in
`%LOCALAPPDATA%\HackerDive\training\dataset.jsonl`. These files fine-tune a small open model on
those examples so it plans your kind of tasks better.

- **On this PC:** Models page > Train my model > Train on this PC. Needs Python 3.10+ and an
  NVIDIA GPU for reasonable speed (CPU works for small runs but is slow). Hacker Dive offers to
  install the Python packages from `requirements.txt` the first time.
- **Online for free:** Train online makes `hackerdive-training.zip` and opens
  `hd_train_colab.ipynb`. Upload both in Google Colab with a T4 GPU.
- **Keep teaching:** train again later with `--base <name>-merged` to continue from your model.
- **Share:** Share model packs the GGUF and your dataset; anyone can add it in Hacker Dive, keep
  teaching it and train it further.

This adapts an existing model (default Qwen2.5-1.5B-Instruct, Apache-2.0) with LoRA. It does not
build a model from nothing. `llama/` holds llama.cpp's GGUF converter (MIT, see its license).
