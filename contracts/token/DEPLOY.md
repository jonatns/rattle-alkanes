# Deploy the Fixed-Cap Token

**Mainnet is on hold.** Follow the [mainnet readiness checklist](../../docs/MAINNET_READINESS.md) before spending BTC. A passing local scorecard still requires a compatible indexer replay, signet rehearsal, independent audit and a separately approved canary.

| Step | Tool | What you get |
| --- | --- | --- |
| Audit `.rt` source | `ra audit contracts/token --json` | Checks deterministic compilation, WASM policy, Z3 obligations, and the embedded VM. |
| Check the release | [`node tools/mainnet-preflight.mjs`](../../tools/mainnet-preflight.mjs) | Read-only checks of the shipped packages. Add `--target PATH.wasm` to include a separate build and `--json` to capture evidence. No wallet access. |
| Estimate a deployment | `ra deploy-plan contracts/token --network signet --fee-rate 2 --json` | Example for rehearsal. Reports hashes, initialization requirements and an illustrative **reveal-only** fee. Preflight estimates commit plus reveal. Neither command produces a PSBT. |
| [Prepare offline](#2-prepare-a-deployment-without-broadcasting) | `node contracts/token/tools/prepare.cjs` with funding JSON, or `node contracts/token/tools/core.cjs` with read-only wallet RPC | A single-use directory containing `plan.json`, `wallet.psbt` and the **already signed** `reveal.hex`. These builders load `contracts/token/dist/token.wasm` and `token.wasm.gz` with the `[1,0,0]` CREATE call. They do not consume `ra deploy-plan` output or `--target`. |
| [Review](#3-protect-the-reveal-and-review-the-wallet-transaction), [sign](#4-sign-and-send-only-when-you-intend-to-spend) and [verify](#5-verify-the-deployment-and-mint) | `contracts/token/tools/check.cjs`, offline hardware wallet, Bitcoin Core and `contracts/token/tools/verify.cjs` | Back up the reveal, check the exact fees, sign the funding PSBT and test admission. Broadcast each transaction only after approval. Resolve the contract ID from the indexed CREATE. |

For the AMM or another contract, use a separately reviewed transaction builder that handles its initialization arguments, assets and refund routing. Substituting a file in `contracts/token/dist/` can leave the wrong call or custody instructions in a valid Bitcoin transaction.

Compare the hash of the tested build in [dist/SHA256SUMS](dist/SHA256SUMS) with your local `contracts/token/dist/token.wasm`.
The included builder embeds `contracts/token/dist/token.wasm.gz` once inside a Taproot BIN envelope. A tool that does its own compression should receive the raw `.wasm` instead.

This is a public mint with no premine and no name or symbol metadata. Each call creates 1,000 tokens (100,000,000,000 raw units) up to 21,000,000 tokens (21,000 mints), with no per-wallet quota or launch delay. Check the economics before committing. No owner can pause or change them later. The build has been exercised on Bitcoin Core regtest and a local Alkanes indexer. It has not been audited or tested on live mainnet.

## 1. Rehearse locally

Use Node.js (>= 22), npm, and, for a new local deployment, Bitcoin Core (`bitcoind` and `bitcoin-cli`) available on `PATH`. From the repository root run:

    npm ci --ignore-scripts
    (cd contracts/token/dist && shasum -a 256 -c SHA256SUMS)
    npm run token:test
    npm run token:regtest
    npm run token:test

The first test replays the supplied deployment without Bitcoin Core. The regtest command creates its own isolated wallet and mines a commit, reveal, and mint locally with networking disabled. It cannot use public coins. `npm run token:test` checks the resulting block replay and every allowed mint. The local ID `2:1` is only a test result. See [README.md](README.md) for the test environment and scope of the proofs.

## 2. Prepare a deployment without broadcasting

A live deployment requires a synchronized Bitcoin node, a loaded wallet containing a **confirmed BTC-only UTXO**, and an Alkanes indexer following the same chain. Check your current indexer's compatibility first. Keep the wallet keys and seed in your wallet. The CLI never needs them.

Choose a native SegWit P2WPKH or Taproot P2TR output that contains no inscriptions, runes or Alkanes. Bitcoin Core alone cannot detect these assets. The tool sends the postage and change to the funding address. It uses one input. The output must cover 1,000 sats of postage, both transaction fees, and at least 546 sats of change.

For Bitcoin Core with the default data directory, supply the network, loaded wallet name, specific outpoint and current fee rate. This example targets mainnet for **preparation only**. Set `RATE` to an integer from 1 to 200 sat/vB using a current estimate. The fee rate of 2 used in regtest is not a recommendation.

    NETWORK=mainnet
    WALLET='your-loaded-wallet'
    COIN='confirmed-funding-txid:vout'
    RATE=2
    DIR=local-plans/deploy
    mkdir -p local-plans
    node contracts/token/tools/core.cjs "$NETWORK" "$WALLET" "$COIN" "$RATE" "$DIR" deploy
    node contracts/token/tools/check.cjs "$DIR"

The script makes read-only local RPC calls and requires a new plan directory. Supported address encodings are `mainnet`, `regtest`, `signet` and `testnet4`. Verify that your chosen network has an active, compatible Alkanes indexer. Only regtest was exercised with actual signed Bitcoin transactions here.

For a separate offline signer, use a local JSON file instead of Core. Replace the example strings with the full raw funding transaction, its transaction ID, and the address owning the selected vout. The tool recomputes the ID and checks the script. You must verify unspent status, ownership and confirmations separately.

    {
      "network": "mainnet",
      "action": "deploy",
      "txid": "64 lowercase hex digits",
      "vout": 0,
      "address": "funding address",
      "fundingHex": "full raw previous transaction in hex",
      "feeRate": 2
    }

    node contracts/token/tools/prepare.cjs request.json "$DIR"
    node contracts/token/tools/check.cjs "$DIR"

## 3. Protect the reveal and review the wallet transaction

**Back up the entire plan directory before signing.** The commit funds a Taproot output controlled by a one-use local key. The tool signs the reveal, discards the key, and writes `reveal.hex` before it writes `wallet.psbt`. The saved reveal is the spending path the tool retains. Losing it after committing can strand the commit output. Do not rebuild the plan, change the commit or fee-bump it by replacement after signing. A different commit transaction ID invalidates the reveal.

- `plan.json` contains the fee totals, destination, expected transaction IDs and contract hash.
- `wallet.psbt` is a base64 PSBT for the wallet-owned funding input.
- `reveal.hex` is the signed child spending commit output 0. It contains the gzip payload and `[1,0,0]` CREATE call. It returns 1,000 sats to your address, alongside the runestone.

Review the outpoint, amounts, address, hash and total fees independently. The checker reconstructs the Taproot commitment and verifies the reveal signature. Set an absolute cap in sats for both transactions together. Require `walletFeeSats + revealFeeSats = totalFeeSats` within that cap. Never sign if an output or fee is unexpected.

## 4. Sign and send only when you intend to spend

Use your wallet to sign the exact `wallet.psbt` and export the finalized raw transaction to `signed.hex` inside the plan directory. **For the mainnet canary, sign on the offline hardware wallet.** Confirm the input and outputs on the device. If it cannot verify the PSBT, stop. With the finalized `signed.hex`, skip the `walletprocesspsbt` and `finalizepsbt` lines below. Keep the package check and admission test.

For a local Bitcoin Core signing wallet on mainnet with `jq`, the following commands sign and test admission without broadcasting. Use the matching `-chain` flag throughout for any other chain.

    umask 077
    BTC=(bitcoin-cli -chain=main -rpcwallet="$WALLET")
    SIGNED=$("${BTC[@]}" walletprocesspsbt "$(cat "$DIR/wallet.psbt")" | jq -er .psbt)
    "${BTC[@]}" finalizepsbt "$SIGNED" | jq -er 'select(.complete) | .hex' > "$DIR/signed.hex"
    node contracts/token/tools/check.cjs "$DIR" "$DIR/signed.hex"
    "${BTC[@]}" testmempoolaccept "$(jq -Rsc '[rtrimstr("\n")]' "$DIR/signed.hex")"

Stop on any failure, missing signature, changed transaction ID or mempool rejection. These commands require a wallet capable of signing the specific input. The next command spends BTC. Only run it after approving the plan.

    "${BTC[@]}" sendrawtransaction "$(cat "$DIR/signed.hex")"

Compare the returned transaction ID with `walletTxid` in `plan.json`. Wait for confirmation. For a deployment, check that the reveal is accepted before broadcasting it. Sending the reveal makes the contract public.

    "${BTC[@]}" testmempoolaccept "$(jq -Rsc '[rtrimstr("\n")]' "$DIR/reveal.hex")"

If `allowed` is true, send the reveal.

    "${BTC[@]}" sendrawtransaction "$(cat "$DIR/reveal.hex")"

A confirmed Bitcoin transaction alone does not guarantee successful Alkanes execution. If the reveal is delayed or fails admission, retain the signed reveal and diagnose the fee or policy issue before changing anything.

## 5. Verify the deployment and mint

After the reveal confirms and your Alkanes indexer catches up, set `ALKANES_RPC` to its Metashrew JSON-RPC endpoint for that network. The following command sends read-only queries. Use a trusted endpoint.

    ALKANES_RPC='https://your-indexer.example/jsonrpc' node contracts/token/tools/verify.cjs "$DIR"

The script reads the CREATE trace at virtual outpoint `revealTxid:3` for this two-output reveal, obtains the assigned ID, compares the full uncompressed WASM, and reads `total_supply`, `cap`, `minted`, `mint_amount`, and `max_supply`. Record and publish the verified `2:N` ID with the reveal transaction ID. Others can mint immediately, so supply may already be positive.

To mint, choose a separate clean funding output and replace `2:N` with the verified ID. The mint cellpack is `[2,N,77]`. The amount is fixed by the contract. Check remaining issuance first, since fees may still be spent if the cap is reached before confirmation.

    COIN='different-clean-txid:vout'
    DIR=local-plans/mint
    node contracts/token/tools/core.cjs "$NETWORK" "$WALLET" "$COIN" "$RATE" "$DIR" mint '2:N'
    node contracts/token/tools/check.cjs "$DIR"

Follow the wallet signing and first broadcast steps only. A mint is one transaction with no reveal. After indexing, verify the balance at `walletTxid:0` under the confirmed ID. It should contain 100,000,000,000 raw units, or 1,000 tokens. Protect this output from ordinary BTC coin selection. Use an Alkanes-aware wallet for transfers.
