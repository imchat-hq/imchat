/**
 * ai 领域文案
 */
export const aiZh = {
  // 页面
  'ai.subtitle': '基于企业知识库 · 回答均附引用来源 · 按部门权限隔离',

  // 对话区
  'ai.emptyTitle': '向 AI 助手提问企业制度、流程、规范等问题',
  'ai.emptySub': '回答仅基于你有权访问的知识库文档，均附原文引用与置信度',
  'ai.suggestionReimburse': '报销流程是什么？',
  'ai.suggestionLeave': '年假如何申请？',
  'ai.suggestionConfidential': '公司的保密制度有哪些？',
  'ai.thinking': '思考中…',
  'ai.noBasis': '知识库中未找到相关依据（可能是文档未摄取，或超出了你的部门可见范围）',
  'ai.citations': '引用来源',
  'ai.confidence': '置信度 {confidence}%',
  'ai.citationSegment': '第 {index} 段',
  'ai.sourceHybrid': '向量+关键词',
  'ai.sourceVector': '向量',
  'ai.sourceKeyword': '关键词',
  'ai.extractiveHint': '摘录式回答（开发模式）· 配置 LLM 后端后切换为生成式',
  'ai.inputPlaceholder': '向 AI 助手提问…（Enter 发送，Shift+Enter 换行）',
  'ai.send': '发送',
  'ai.stop': '停止',

  // 知识库
  'ai.kbTitle': '知识库',
  'ai.docCount': '{count} 篇',
  'ai.noDocs': '暂无文档，上传后即可问答',
  'ai.chunkCount': '{count} 块',
  'ai.deleteDoc': '删除文档',
  'ai.deleteConfirm': '删除知识库文档「{name}」？已摄取的内容将不可再被检索。',
  'ai.visibleAll': '全员可见',
  'ai.visibleLimited': '限定：{depts}',
  'ai.deptListSeparator': '、',
  'ai.uploadDoc': '上传文档',
  'ai.fileSizeSuffix': '（{size}）',
  'ai.deptsPlaceholder': '可见部门，逗号分隔（空 = 全员）',
  'ai.startIngest': '开始摄取',
  'ai.ingesting': '摄取中 {pct}%',
  'ai.cancel': '取消',
  'ai.uploadNote': '支持 Markdown / 文本 / PDF / Word / Excel / PPT（docx/xlsx/pptx）；仅管理员可上传维护',
  'ai.kbAdminNote': '知识库由管理员维护；你可以直接提问，答案仅基于你有权访问的文档',

  // API 错误
  'ai.uploadResponseParseFailed': '上传响应解析失败',
  'ai.uploadNetworkError': '上传失败：网络错误',
  'ai.uploadCancelled': '上传已取消',
  'ai.networkUnavailable': '网络不可用（AI 服务未启动？）',
  'ai.emptyResponse': '响应体为空',
  'ai.serviceError': 'AI 服务错误',
  'ai.requestHttpFailed': '请求失败（HTTP {status}）',
} as const;

export const aiEn: Record<keyof typeof aiZh, string> = {
  // Page
  'ai.subtitle': 'Based on the enterprise knowledge base · Answers include citations · Isolated by department permissions',

  // Chat
  'ai.emptyTitle': 'Ask the AI assistant about company policies, processes, guidelines and more',
  'ai.emptySub': 'Answers are based only on knowledge base documents you can access, with source citations and confidence scores',
  'ai.suggestionReimburse': 'What is the reimbursement process?',
  'ai.suggestionLeave': 'How do I apply for annual leave?',
  'ai.suggestionConfidential': 'What are the company confidentiality rules?',
  'ai.thinking': 'Thinking…',
  'ai.noBasis': 'No relevant evidence found in the knowledge base (documents may not be ingested yet, or they are outside your department\'s visibility)',
  'ai.citations': 'Citations',
  'ai.confidence': 'Confidence {confidence}%',
  'ai.citationSegment': 'Segment {index}',
  'ai.sourceHybrid': 'Vector + keyword',
  'ai.sourceVector': 'Vector',
  'ai.sourceKeyword': 'Keyword',
  'ai.extractiveHint': 'Extractive answer (dev mode) · Configure an LLM backend to switch to generative answers',
  'ai.inputPlaceholder': 'Ask the AI assistant… (Enter to send, Shift+Enter for a new line)',
  'ai.send': 'Send',
  'ai.stop': 'Stop',

  // Knowledge base
  'ai.kbTitle': 'Knowledge base',
  'ai.docCount': '{count} docs',
  'ai.noDocs': 'No documents yet. Upload one to start asking questions.',
  'ai.chunkCount': '{count} chunks',
  'ai.deleteDoc': 'Delete document',
  'ai.deleteConfirm': 'Delete knowledge base document "{name}"? Ingested content will no longer be searchable.',
  'ai.visibleAll': 'Visible to all',
  'ai.visibleLimited': 'Limited to: {depts}',
  'ai.deptListSeparator': ', ',
  'ai.uploadDoc': 'Upload document',
  'ai.fileSizeSuffix': ' ({size})',
  'ai.deptsPlaceholder': 'Visible departments, comma-separated (empty = everyone)',
  'ai.startIngest': 'Start ingestion',
  'ai.ingesting': 'Ingesting {pct}%',
  'ai.cancel': 'Cancel',
  'ai.uploadNote': 'Supports Markdown / text / PDF / Word / Excel / PPT (docx/xlsx/pptx); only administrators can upload and manage',
  'ai.kbAdminNote': 'The knowledge base is maintained by administrators. You can ask questions directly; answers are based only on documents you can access.',

  // API errors
  'ai.uploadResponseParseFailed': 'Failed to parse upload response',
  'ai.uploadNetworkError': 'Upload failed: network error',
  'ai.uploadCancelled': 'Upload cancelled',
  'ai.networkUnavailable': 'Network unavailable (is the AI service running?)',
  'ai.emptyResponse': 'Empty response body',
  'ai.serviceError': 'AI service error',
  'ai.requestHttpFailed': 'Request failed (HTTP {status})',
};
