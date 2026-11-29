import type { BuiltinToolInfo } from "../services/tauri";

export type SkillMarketSource = "anthropic-official" | "openai-curated";

/** Step6/6d: guided prompt for creating a brand-new skill through chat.
 *  Routes the agent through `skill_manage create` (draft) → edit → the
 *  user promotes it in the Evolution tab, keeping humans in the loop. */
export function buildSkillCreatorPrompt(
  tools: BuiltinToolInfo[],
  language: "zh" | "en",
): string {
  const toolSurface = formatToolSurface(tools);
  if (language === "zh") {
    return `请作为 Piscis 技能创建向导，通过对话引导我创建一个新技能，并直接开始执行（无需等待我确认）。

## 工作流程
1. 先问我三个问题（一次问完）：
   - 这个技能要解决什么重复性任务？（场景与输入输出）
   - 它需要哪些工具/依赖？（对照下方工具面，缺失的要说明）
   - 触发条件是什么？（用户说什么话 / 什么场景应自动想起它）
2. 根据我的回答，使用 \`skill_manage\` 的 \`create\` 生成草稿（draft），填写规范 frontmatter：name、description、tools、triggers。
3. 正文按「何时用 / 步骤 / 验收标准」组织；每一步只引用下方真实存在的工具，不得编造。
4. 完成后用 \`skill_manage\` 的 \`list\` 确认草稿存在，并提示我到「技能 → 进化」标签页审阅并晋升（promote）。
5. 如果我中途给出新的需求变化，用 \`skill_manage\` 的 \`patch\` 增量修改，不要重建。

## Piscis 可用工具面（当前实例）
${toolSurface}

## 约束
- 只创建草稿（draft），不要直接安装或修改已安装技能。
- 不要编造本机不存在的工具或 MCP。
- 全程使用我与你对话的语言（中文）。`;
  }
  return `Act as the Piscis skill creation wizard. Guide me through creating a new skill via conversation, then start executing immediately (no confirmation needed).

## Workflow
1. First ask me three questions in one message:
   - What repetitive task should this skill solve? (inputs/outputs)
   - Which tools/dependencies does it need? (check against the tool surface below; call out anything missing)
   - What should trigger it? (what the user says / when it should be recalled)
2. Based on my answers, use \`skill_manage\` \`create\` to generate a draft with proper frontmatter: name, description, tools, triggers.
3. Structure the body as "When to use / Steps / Acceptance criteria"; reference only tools that actually exist below.
4. Finish by using \`skill_manage\` \`list\` to confirm the draft exists, and tell me to review + promote it in the Skills → Evolution tab.
5. If requirements change mid-conversation, use \`skill_manage\` \`patch\` for incremental edits instead of recreating.

## Piscis tool surface (this instance)
${toolSurface}

## Constraints
- Only create drafts; never install or modify installed skills.
- Do not invent tools or MCP servers that are not listed above.
- Reply in the language I am using (English).`;
}

export interface SkillAdaptationTarget {
  market: SkillMarketSource;
  bundleName: string;
  bundleDescription?: string;
  skillNames: string[];
  sourcePath?: string;
  sourceTag: string;
}

function formatToolSurface(tools: BuiltinToolInfo[]): string {
  return tools
    .map((t) => `- ${t.name}${t.windows_only ? " (Windows)" : ""}: ${t.description}`)
    .join("\n");
}

export function buildSkillAdaptationPrompt(
  target: SkillAdaptationTarget,
  tools: BuiltinToolInfo[],
  language: "zh" | "en",
): string {
  const skillList = target.skillNames.map((s) => `- ${s}`).join("\n");
  const toolSurface = formatToolSurface(tools);
  const marketLabel =
    target.market === "anthropic-official"
      ? language === "zh"
        ? "Anthropic 官方插件市场"
        : "Anthropic official plugin market"
      : language === "zh"
        ? "OpenAI Curated 技能市场"
        : "OpenAI curated skills market";

  if (language === "zh") {
    return `请作为 Piscis 技能适配工程师，对以下来自「${marketLabel}」的技能包进行全面兼容性检查与适应性改写，并直接开始执行（无需等待我确认）。

## 技能包
- 来源标记：\`${target.sourceTag}\`
- 名称：${target.bundleName}
${target.bundleDescription ? `- 说明：${target.bundleDescription}` : ""}
${target.sourcePath ? `- 仓库路径：${target.sourcePath}` : ""}
- 待处理技能：
${skillList}

## 你的任务
1. 使用 \`skill_list\` 查看当前已安装技能，定位上述技能（config 中 source / lifecycle 对应 \`${target.sourceTag}\`）。若尚未安装，先明确提示用户返回技能页点击「安装」后再继续。
2. 逐个读取对应 SKILL.md 及附属 scripts/references（如有）。
3. 对照下方「Piscis 可用工具面」，检查每个技能引用的工具、CLI、平台假设、外部 API 是否与本机 Piscis 桌面环境兼容。
4. 输出问题清单：工具缺失、平台不符、依赖未满足、Codex/ChatGPT/Claude Code 特有流程无法复现等。
5. 使用 \`skill_manage\` 对每个技能做适应性改写：保留业务意图，将步骤映射到 Piscis 已有工具；补充 Windows/桌面说明；删除不可执行步骤；更新 frontmatter 的 \`tools\` 字段。
6. 用 \`plan_todo\` 跟踪「检查 → 改写 → 验收」进度；完成后给出简短验收清单（已修复项 + 仍需用户手动配置项）。

## Piscis 可用工具面（当前实例）
${toolSurface}

## 约束
- 不要删除技能；优先 patch 改写。仅当完全无法适配时才建议卸载并说明原因。
- 改写后的 SKILL.md 必须符合 Piscis skill_manage 格式（frontmatter 含 name、description、tools 等）。
- 不要编造本机不存在的工具或 MCP；缺失能力须在验收清单中明确标注。`;
  }

  return `Act as a Piscis skill adaptation engineer. Perform a full compatibility review and adaptive rewrite for the following bundle from the **${marketLabel}**, then start executing immediately (no need to wait for my confirmation).

## Bundle
- Source tag: \`${target.sourceTag}\`
- Name: ${target.bundleName}
${target.bundleDescription ? `- Description: ${target.bundleDescription}` : ""}
${target.sourcePath ? `- Repo path: ${target.sourcePath}` : ""}
- Skills to process:
${skillList}

## Your tasks
1. Use \`skill_list\` to locate installed skills matching source tag \`${target.sourceTag}\`. If missing, tell the user to install from the Skills market first, then stop.
2. Read each SKILL.md plus scripts/references when present.
3. Compare against the Piscis tool surface below; flag missing tools, platform mismatches, unmet dependencies, and Codex/ChatGPT/Claude Code-only flows.
4. Use \`skill_manage\` to adapt each skill: preserve intent, remap steps to Piscis tools, add desktop/Windows notes, remove impossible steps, update frontmatter \`tools\`.
5. Track progress with \`plan_todo\`; finish with a short acceptance checklist (fixed items + manual setup still required).

## Piscis tool surface (this instance)
${toolSurface}

## Constraints
- Do not delete skills unless truly unmappable; prefer patch rewrites.
- Output SKILL.md must remain valid for Piscis skill_manage.
- Do not invent tools or MCP servers that are not listed above.`;
}
