#!/usr/bin/env python3
"""Hacker Dive trainer: fine-tune a small open model on your own Hacker Dive examples.

It adapts an existing model (default Qwen2.5-1.5B-Instruct) with LoRA, merges the result and
writes a GGUF file that Hacker Dive loads like any other model. It does not build a model from
nothing. Needs: torch, transformers, peft, gguf, sentencepiece (see requirements.txt).

Usage:
  python hd_train.py --data dataset.jsonl --name MyDive
  python hd_train.py --data dataset.jsonl --name MyDive --base path/to/an/earlier/merged/model
"""
import argparse, json, os, random, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))


def log(msg):
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


def load_examples(path):
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                msgs = json.loads(line)["messages"]
            except Exception:
                continue
            if len(msgs) >= 3 and msgs[-1]["role"] == "assistant":
                rows.append(msgs)
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", required=True)
    ap.add_argument("--name", default="MyDive")
    ap.add_argument("--base", default="Qwen/Qwen2.5-1.5B-Instruct")
    ap.add_argument("--out", default=os.path.join(HERE, "out"))
    ap.add_argument("--epochs", type=int, default=3)
    ap.add_argument("--lr", type=float, default=2e-4)
    ap.add_argument("--rank", type=int, default=16)
    ap.add_argument("--max-len", type=int, default=768)
    ap.add_argument("--quant", default="Q4_K_M", help="Q4_K_M, Q8_0 or f16 (no quantizing)")
    ap.add_argument("--quantize-exe", default="", help="path to llama-quantize(.exe)")
    args = ap.parse_args()

    import torch
    from transformers import AutoModelForCausalLM, AutoTokenizer
    from peft import LoraConfig, get_peft_model

    rows = load_examples(args.data)
    if len(rows) < 1:
        sys.exit("No training examples found. Teach Hacker Dive a task or finish a few chains first.")
    log(f"{len(rows)} examples from {args.data}")

    gpu = torch.cuda.is_available()
    device = "cuda" if gpu else "cpu"
    dtype = torch.bfloat16 if gpu and torch.cuda.is_bf16_supported() else (torch.float16 if gpu else torch.float32)
    log(f"Training on {'GPU ' + torch.cuda.get_device_name(0) if gpu else 'CPU (slow; a GPU or the online notebook is much faster)'}")

    tok = AutoTokenizer.from_pretrained(args.base)
    if tok.pad_token is None:
        tok.pad_token = tok.eos_token
    model = AutoModelForCausalLM.from_pretrained(args.base, torch_dtype=dtype).to(device)

    # Only the assistant's answer is learned; the goal is context.
    samples = []
    for msgs in rows:
        prompt = tok.apply_chat_template(msgs[:-1], tokenize=False, add_generation_prompt=True)
        full = prompt + msgs[-1]["content"] + (tok.eos_token or "")
        p_ids = tok(prompt, add_special_tokens=False)["input_ids"]
        f_ids = tok(full, add_special_tokens=False)["input_ids"]
        a_ids = f_ids[len(p_ids):]
        if not a_ids:
            continue
        a_ids = a_ids[: args.max_len // 2]
        # Keep the whole answer; trim the start of a long prompt instead.
        p_ids = p_ids[-(args.max_len - len(a_ids)):]
        samples.append((p_ids + a_ids, [-100] * len(p_ids) + a_ids))
    if not samples:
        sys.exit("The examples had no answers to learn from.")

    targets = [n for n in ("q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj")
               if any(n in name for name, _ in model.named_modules())]
    model = get_peft_model(model, LoraConfig(r=args.rank, lora_alpha=args.rank * 2, lora_dropout=0.05,
                                             target_modules=targets or None, task_type="CAUSAL_LM"))
    opt = torch.optim.AdamW([p for p in model.parameters() if p.requires_grad], lr=args.lr)
    model.train()
    steps = 0
    for epoch in range(args.epochs):
        random.shuffle(samples)
        total = 0.0
        for ids, labels in samples:
            x = torch.tensor([ids], device=device)
            y = torch.tensor([labels], device=device)
            loss = model(input_ids=x, labels=y).loss
            loss.backward()
            opt.step()
            opt.zero_grad()
            total += float(loss)
            steps += 1
        log(f"epoch {epoch + 1}/{args.epochs}: loss {total / len(samples):.4f}")

    merged_dir = os.path.join(args.out, f"{args.name}-merged")
    log("Merging the adapter into the model")
    model = model.merge_and_unload()
    model.save_pretrained(merged_dir, safe_serialization=True)
    tok.save_pretrained(merged_dir)

    convert = os.path.join(HERE, "llama", "convert_hf_to_gguf.py")
    f16 = os.path.join(args.out, f"{args.name}-F16.gguf")
    log("Writing GGUF")
    env = dict(os.environ, PYTHONPATH=os.path.join(HERE, "llama", "gguf-py") + os.pathsep + os.environ.get("PYTHONPATH", ""))
    subprocess.check_call([sys.executable, convert, merged_dir, "--outfile", f16, "--outtype", "f16"], env=env)
    final = f16
    if args.quant.lower() != "f16":
        exe = args.quantize_exe or shutil.which("llama-quantize") or ""
        if exe and os.path.exists(exe):
            final = os.path.join(args.out, f"{args.name}-{args.quant}.gguf")
            log(f"Quantizing to {args.quant}")
            subprocess.check_call([exe, f16, final, args.quant])
            os.remove(f16)
        else:
            log("llama-quantize not found, keeping the F16 file")
    card = os.path.join(args.out, f"{args.name}-README.md")
    with open(card, "w", encoding="utf-8") as f:
        f.write(f"# {args.name}\n\nFine-tuned with Hacker Dive from {args.base} on {len(rows)} examples "
                f"({args.epochs} epochs, LoRA rank {args.rank}).\nKeep teaching it and train again with "
                f"--base {args.name}-merged to continue.\nBase model license applies.\n")
    log(f"DONE {final}")


if __name__ == "__main__":
    main()
