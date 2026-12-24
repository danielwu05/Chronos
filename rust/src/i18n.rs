//! Translations of the texts the Rust side shows (messages returned to the app, block
//! pages, activity labels, YouTube types, holidays, built-in challenge texts).
//! Source texts are Portuguese; `{}` marks a variable part (template). Generated from the
//! app translations (Chinese Traditional via OpenCC s2twp).

/// (pt-BR, en-US, zh-Hans, zh-Hant)
pub static ENTRIES: &[(&str, &str, &str, &str)] = &[
    ("Sexta-feira Santa", "Good Friday", "耶稣受难日", "耶穌受難日"),
    ("Feriado personalizado", "Custom holiday", "自定义节假日", "自定義節假日"),
    ("AdGuard Família (bloqueia adulto + força SafeSearch)", "AdGuard Family (blocks adult + forces SafeSearch)", "AdGuard 家庭版（屏蔽成人内容 + 强制安全搜索）", "AdGuard 家庭版（遮蔽成人內容 + 強制安全搜尋）"),
    ("Cloudflare Família (1.1.1.3)", "Cloudflare Family (1.1.1.3)", "Cloudflare 家庭版（1.1.1.3）", "Cloudflare 家庭版（1.1.1.3）"),
    ("Cota de feriado salva.", "Holiday quota saved.", "节假日额度已保存。", "節假日額度已儲存。"),
    ("Fuso do sistema mudou de {} para {}; o Chronos continua em {}", "System timezone changed from {} to {}; Chronos stays on {}", "系统时区已从 {} 更改为 {}；Chronos 仍保持在 {}", "系統時區已從 {} 變更為 {}；Chronos 仍保持在 {}"),
    ("Desative o Anti-Burla para trocar o fuso", "Turn off Anti-Bypass to change the timezone", "请先关闭防绕过再更改时区", "請先關閉防繞過再變更時區"),
    ("Fuso horário inválido.", "Invalid timezone.", "无效的时区。", "無效的時區。"),
    ("Fuso horário alterado para {}.", "Timezone changed to {}.", "时区已更改为 {}。", "時區已變更為 {}。"),
    ("Dispositivo pareado com sucesso!", "Device paired!", "设备配对成功！", "裝置配對成功！"),
    ("Erro ao processar pareamento: {}", "Error while pairing: {}", "配对出错：{}", "配對出錯：{}"),
    ("Erro ao reiniciar onboarding: {}", "Error restarting setup: {}", "重新开始设置出错：{}", "重新開始設定出錯：{}"),
    ("Banco de dados reiniciado com sucesso! Regras e tokens restaurados.", "Database reset! Rules and tokens restored.", "数据库已重置！规则和令牌已恢复。", "資料庫已重置！規則和令牌已恢復。"),
    ("Erro ao reiniciar banco: {}", "Error resetting the database: {}", "重置数据库出错：{}", "重置資料庫出錯：{}"),
    ("Catraca da entidade '{}' destravada com sucesso!", "Ratchet of '{}' unlocked!", "“{}”的棘轮已解锁！", "“{}”的棘輪已解鎖！"),
    ("Erro ao destravar catraca: {}", "Error unlocking the ratchet: {}", "解锁棘轮出错：{}", "解鎖棘輪出錯：{}"),
    ("Erro ao recarregar tokens: {}", "Error refilling tokens: {}", "补充令牌出错：{}", "補充令牌出錯：{}"),
    ("Erro ao salvar regra: {}", "Error saving the rule: {}", "保存规则出错：{}", "儲存規則出錯：{}"),
    ("Erro ao remover regra: {}", "Error removing the rule: {}", "删除规则出错：{}", "刪除規則出錯：{}"),
    ("Erro ao atualizar bloqueio: {}", "Error updating the block: {}", "更新屏蔽出错：{}", "更新遮蔽出錯：{}"),
    ("Grupo de Lista Branca '{}' salvo com sucesso!", "Allowlist group '{}' saved!", "白名单分组“{}”已保存！", "白名單分組“{}”已儲存！"),
    ("Erro ao salvar Grupo de Lista Branca: {}", "Error saving the allowlist group: {}", "保存白名单分组出错：{}", "儲存白名單分組出錯：{}"),
    ("Grupo de Lista Branca removido com sucesso!", "Allowlist group removed!", "白名单分组已删除！", "白名單分組已刪除！"),
    ("Erro ao remover Grupo de Lista Branca: {}", "Error removing the allowlist group: {}", "删除白名单分组出错：{}", "刪除白名單分組出錯：{}"),
    ("Erro ao revisar quarentena: {}", "Error reviewing quarantine: {}", "审核隔离项出错：{}", "稽核隔離項出錯：{}"),
    ("Sem dados", "No data", "暂无数据", "暫無資料"),
    ("Tema alterado para '{}'.", "Theme changed to '{}'.", "主题已切换为“{}”。", "主題已切換為“{}”。"),
    ("Filtros de foco atualizados com sucesso.", "Focus filters updated.", "专注过滤器已更新。", "專注過濾器已更新。"),
    ("Erro ao salvar idioma: {}", "Error saving the language: {}", "保存语言出错：{}", "儲存語言出錯：{}"),
    ("Tipos personalizados do YouTube salvos.", "Custom YouTube types saved.", "自定义 YouTube 类型已保存。", "自定義 YouTube 型別已儲存。"),
    ("Falha ao salvar filtros de foco no banco de dados.", "Failed to save focus filters to the database.", "保存专注过滤器到数据库失败。", "儲存專注過濾器到資料庫失敗。"),
    ("'{}' ativo via '{}'", "'{}' active via '{}'", "“{}”通过“{}”激活", "“{}”通過“{}”啟用"),
    ("Cota atualizada para {} segundos.", "Quota updated to {} seconds.", "额度已更新为 {} 秒。", "額度已更新為 {} 秒。"),
    ("Falha ao falar com o cofre do Chronos: {}", "Couldn't reach the Chronos vault: {}", "无法连接 Chronos 保险库：{}", "無法連線 Chronos 保險庫：{}"),
    ("O cofre do Chronos recusou o desbloqueio.", "The Chronos vault refused the unlock.", "Chronos 保险库拒绝了解锁。", "Chronos 保險庫拒絕瞭解鎖。"),
    ("Aguardando cadastro de regras", "Waiting for rules to be set up", "等待设置规则", "等待設定規則"),
    ("Nenhuma regra de bloqueio criada", "No block rules created", "尚未创建屏蔽规则", "尚未建立遮蔽規則"),
    ("Conteúdo Bloqueado no Launcher", "Content blocked in the launcher", "启动器中的内容已被屏蔽", "啟動器中的內容已被遮蔽"),
    ("{} bloqueado ({})", "{} blocked ({})", "{} 已被屏蔽（{}）", "{} 已被遮蔽（{}）"),
    ("Certificado CA do proxy não encontrado. Inicie o proxy do Chronos ao menos uma vez primeiro.", "Proxy CA certificate not found. Start the Chronos proxy at least once first.", "未找到代理 CA 证书。请先至少启动一次 Chronos 代理。", "未找到代理 CA 證書。請先至少啟動一次 Chronos 代理。"),
    ("Proteção de loja/comunidade ativada ({} atalho(s) de launcher configurado(s) + CA NSS). Reinicie a Steam/Heroic/Lutris para aplicar na loja interna.", "Store/community protection on ({} launcher shortcut(s) set up + NSS CA). Restart Steam/Heroic/Lutris to apply it to the built-in store.", "商店/社区保护已开启（已配置 {} 个启动器快捷方式 + NSS CA）。请重启 Steam/Heroic/Lutris 以应用到内置商店。", "商店/社群保護已開啟（已配置 {} 個啟動器快捷方式 + NSS CA）。請重啟 Steam/Heroic/Lutris 以應用到內建商店。"),
    ("Bloqueado pelo filtro de nome", "Blocked by the name filter", "已被名称过滤器屏蔽", "已被名稱過濾器遮蔽"),
    ("Bloqueado pela tag", "Blocked by the tag", "已被标签屏蔽", "已被標籤遮蔽"),
    ("Filtro de Jogos & Launchers", "Games & launchers filter", "游戏与启动器过滤器", "遊戲與啟動器過濾器"),
    ("Jogo / Conteúdo Filtrado", "Game / filtered content", "游戏/已过滤内容", "遊戲/已過濾內容"),
    ("Limite diário", "Daily limit", "每日限制", "每日限制"),
    ("Texto do desafio incorreto", "Wrong challenge text", "挑战文本不正确", "挑戰文本不正確"),
    ("Assinatura em base64 inválida", "Invalid base64 signature", "无效的 base64 签名", "無效的 base64 簽名"),
    ("Manifesto inválido: {}", "Invalid manifest: {}", "无效的清单：{}", "無效的清單：{}"),
    ("Manifesto sem versão", "Manifest without a version", "清单缺少版本号", "清單缺少版本號"),
    ("Anti-Burla ativo: desative para remover tags/nomes ou desligar o filtro.", "Anti-Bypass on: turn it off to remove tags/names or disable the filter.", "防绕过已开启：关闭后才能移除标签/名称或停用过滤器。", "防繞過已開啟：關閉後才能移除標籤/名稱或停用過濾器。"),
    ("Ao esconder, virar olho arrastável", "When hidden, become a draggable eye", "隐藏时变成可拖动的眼睛", "隱藏時變成可拖動的眼睛"),
    ("Bloqueado", "Blocked", "已屏蔽", "已遮蔽"),
    ("Bloqueado em", "Blocked on", "已屏蔽：", "已遮蔽："),
    ("Bloquear Conteúdo +18", "Block 18+ content", "屏蔽 18+ 内容", "遮蔽 18+ 內容"),
    ("Bloquear Feed Principal", "Block main feed", "屏蔽主信息流", "遮蔽主資訊流"),
    ("Bloquear Feed Recomendado", "Block recommended feed", "屏蔽推荐信息流", "遮蔽推薦資訊流"),
    ("Bloquear Feed de Notícias", "Block news feed", "屏蔽动态消息", "遮蔽動態訊息"),
    ("Bloquear Notificações / Badges", "Block notifications / badges", "屏蔽通知/角标", "遮蔽通知/角標"),
    ("Bloquear Reels", "Block Reels", "屏蔽 Reels", "遮蔽 Reels"),
    ("Bloquear Playables", "Block Playables", "屏蔽 Playables", "遮蔽 Playables"),
    ("Bloquear Shorts", "Block Shorts", "屏蔽 Shorts", "遮蔽 Shorts"),
    ("Bloquear Timeline", "Block timeline", "屏蔽时间线", "遮蔽時間線"),
    ("Bloquear jogos por tag/nome (Launchers & Web)", "Block games by tag/name (launchers & web)", "按标签/名称屏蔽游戏（启动器和网页）", "按標籤/名稱遮蔽遊戲（啟動器和網頁）"),
    ("Buscar jogo na Steam...", "Search a game on Steam...", "在 Steam 上搜索游戏...", "在 Steam 上搜索遊戲..."),
    ("Buscar tag (ex: Ação, Souls-like, Terror)...", "Search a tag (e.g. Action, Souls-like, Horror)...", "搜索标签（如：动作、类魂、恐怖）...", "搜尋標籤（如：動作、類魂、恐怖）..."),
    ("Cota:", "Quota:", "额度：", "額度："),
    ("Filtros", "Filters", "过滤器", "過濾器"),
    ("Filtros de foco ativos em", "Focus filters active on", "专注过滤器已作用于", "專注過濾器已作用於"),
    ("Fora do navegador", "Outside the browser", "浏览器之外", "瀏覽器之外"),
    ("Jogos bloqueados por nome", "Games blocked by name", "按名称屏蔽的游戏", "按名稱遮蔽的遊戲"),
    ("Já está na lista.", "Already in the list.", "已在列表中。", "已在列表中。"),
    ("LAUNCHERS & JOGOS", "LAUNCHERS & GAMES", "启动器与游戏", "啟動器與遊戲"),
    ("Modo Preto e Branco (Grayscale)", "Black and white mode (grayscale)", "黑白模式（灰度）", "黑白模式（灰度）"),
    ("Monitorando", "Monitoring", "正在监控", "正在監控"),
    ("Nenhum site ou sessão monitorada configurada.", "No monitored sites or sessions set up.", "尚未设置任何受监控的网站或会话。", "尚未設定任何受監控的網站或會話。"),
    ("O tempo aparece aqui quando algo com limite estiver em uso.", "Time shows up here when something with a limit is in use.", "有限制的内容正在使用时，时间会显示在这里。", "有限制的內容正在使用時，時間會顯示在這裡。"),
    ("Ocultar Assuntos do Momento", "Hide trending topics", "隐藏热门话题", "隱藏熱門話題"),
    ("Ocultar Comentários", "Hide comments", "隐藏评论", "隱藏評論"),
    ("Ocultar Feed da Home", "Hide home feed", "隐藏首页信息流", "隱藏首頁資訊流"),
    ("Ocultar Vídeos Relacionados", "Hide related videos", "隐藏相关视频", "隱藏相關影片"),
    ("Opacidade", "Opacity", "不透明度", "不透明度"),
    ("PÍLULA", "PILL", "胶囊", "膠囊"),
    ("Pílula & Filtros de Foco", "Pill & focus filters", "胶囊与专注过滤器", "膠囊與專注過濾器"),
    ("SITES E SESSÕES MONITORADAS", "MONITORED SITES & SESSIONS", "受监控的网站和会话", "受監控的網站和會話"),
    ("Tags bloqueadas", "Blocked tags", "已屏蔽的标签", "已遮蔽的標籤"),
    ("Tamanho", "Size", "大小", "大小"),
    ("Tempo", "Time", "时间", "時間"),
    ("navegador", "browser", "浏览器", "瀏覽器"),
    ("Pílula atualizada", "Pill updated", "胶囊已更新", "膠囊已更新"),
    ("Adicionado", "Added", "已添加", "已新增"),
    ("Removido", "Removed", "已移除", "已移除"),
    ("Filtro ativado", "Filter on", "过滤器已开启", "過濾器已開啟"),
    ("Filtro desativado", "Filter off", "过滤器已关闭", "過濾器已關閉"),
    ("BLOQUEADO", "BLOCKED", "已屏蔽", "已遮蔽"),
    ("Navegação livre", "Free browsing", "自由浏览", "自由瀏覽"),
    ("Contando agora", "Counting now", "正在计时", "正在計時"),
    ("Em pausa", "Paused", "已暂停", "已暫停"),
    ("Consumido:", "Used:", "已用：", "已用："),
    ("Fichas:", "Tokens:", "令牌：", "令牌："),
    ("Sem limite ativo neste site", "No active limit on this site", "此网站没有生效的限制", "此網站沒有生效的限制"),
    ("Nada sendo contado", "Nothing being counted", "没有正在计时的内容", "沒有正在計時的內容"),
    ("Nenhum limite configurado", "No limits set up", "尚未设置任何限制", "尚未設定任何限制"),
    ("Curto demais: {} de {} caracteres.", "Too short: {} of {} characters.", "太短：{} / {} 个字符。", "太短：{} / {} 個字元。"),
    ("Texto fácil demais (\"{}…\"): {}", "Text too easy (\"{}…\"): {}", "文本太简单（“{}…”）：{}", "文本太簡單（“{}…”）：{}"),
    ("Poucas palavras: escreva frases (pelo menos 20 palavras).", "Too few words: write sentences (at least 20 words).", "单词太少：请写完整的句子（至少 20 个词）。", "單詞太少：請寫完整的句子（至少 20 個詞）。"),
    ("Muitas palavras repetidas.", "Too many repeated words.", "重复的词太多。", "重複的詞太多。"),
    ("Uma palavra se repete demais.", "One word is repeated too often.", "某个词重复次数过多。", "某個詞重複次數過多。"),
    ("Poucas letras diferentes.", "Too few different letters.", "不同的字母太少。", "不同的字母太少。"),
    ("Letras repetidas em sequência.", "Repeated letters in a row.", "有连续重复的字母。", "有連續重複的字母。"),
    ("O texto é um mesmo trecho repetido.", "The text is the same chunk repeated.", "文本是同一段内容的重复。", "文本是同一段內容的重複。"),
    ("Sequência de teclado (qwerty, asdf, 12345…).", "Keyboard sequence (qwerty, asdf, 12345…).", "包含键盘序列（qwerty、asdf、12345…）。", "包含鍵盤序列（qwerty、asdf、12345…）。"),
    ("Textos do desafio salvos.", "Challenge texts saved.", "挑战文本已保存。", "挑戰文本已儲存。"),
    ("App '{}' no navegador", "App '{}' in the browser", "应用“{}”在浏览器中", "應用「{}」在瀏覽器中"),
    ("Entidade '{}' bloqueada completamente!", "'{}' fully blocked!", "已完全拦截“{}”！", "已完全攔截「{}」！"),
    ("Item de quarentena REJEITADO e bloqueado.", "Quarantine item REJECTED and blocked.", "隔离项目已被拒绝并拦截。", "隔離項目已被拒絕並攔截。"),
    ("Anti-Burla ativo: não é possível liberar a guia anônima agora.", "Anti-Bypass on: incognito can't be allowed now.", "防绕过已开启：现在无法允许无痕模式。", "防繞過已開啟：現在無法允許無痕模式。"),
    ("Anti-Burla ativo: desative-o antes de colocar este aparelho sob um responsável.", "Anti-Bypass on: turn it off before placing this device under a guardian.", "防绕过已开启：请先关闭它，再将此设备交由监护人管理。", "防繞過已開啟：請先關閉它，再將此裝置交由監護人管理。"),
    ("Anti-Burla ativo: não é possível liberar o modo convidado agora.", "Anti-Bypass on: guest mode can't be allowed now.", "防绕过已开启：现在无法允许访客模式。", "防繞過已開啟：現在無法允許訪客模式。"),
    ("Filtro de conteúdo adulto salvo.", "Adult content filter saved.", "成人内容过滤已保存。", "成人內容過濾已儲存。"),
    ("Configuração inicial concluída com sucesso!", "Initial setup finished!", "初始设置已完成！", "初始設定已完成！"),
    ("Erro ao salvar configuração: {}", "Error saving settings: {}", "保存设置时出错：{}", "儲存設定時出錯：{}"),
    ("Código ou senha de pareamento incorretos.", "Wrong pairing code or password.", "配对码或密码错误。", "配對碼或密碼錯誤。"),
    ("Onboarding reiniciado! A tela de configuração será exibida no próximo início.", "Setup restarted! The setup screen will show on the next start.", "设置向导已重置！下次启动时将显示设置页面。", "設定嚮導已重置！下次啟動時將顯示設定頁面。"),
    ("Consumo diário zerado com sucesso! Cota renovada.", "Daily usage reset! Quota renewed.", "今日用量已清零！配额已恢复。", "今日用量已清零！配額已恢復。"),
    ("Erro ao zerar consumo diário: {}", "Error resetting daily usage: {}", "清零今日用量时出错：{}", "清零今日用量時出錯：{}"),
    ("Tokens de emergência restaurados para 2!", "Emergency tokens restored to 2!", "紧急令牌已恢复为 2 个！", "緊急令牌已恢復為 2 個！"),
    ("Modo Nuclear ativado! Nenhuma regra pode ser modificada até o tempo expirar.", "Nuke mode on! No rule can be changed until the time runs out.", "Nuke 模式已开启！时间结束前不能修改任何规则。", "Nuke 模式已開啟！時間結束前不能修改任何規則。"),
    ("Modo Anti-Burla ativado! Para desativar, conclua o desafio de digitação estrito.", "Anti-Bypass mode on! To turn it off, complete the strict typing challenge.", "防绕过模式已开启！要关闭，请完成严格打字挑战。", "防繞過模式已開啟！要關閉，請完成嚴格打字挑戰。"),
    ("Modo Anti-Burla desativado com sucesso!", "Anti-Bypass mode turned off!", "防绕过模式已关闭！", "防繞過模式已關閉！"),
    ("Regra '{}' salva com sucesso!", "Rule '{}' saved!", "规则“{}”已保存！", "規則“{}”已儲存！"),
    ("Regra '{}' removida com sucesso!", "Rule '{}' removed!", "规则“{}”已删除！", "規則“{}”已刪除！"),
    ("Bloqueio total de '{}' desativado!", "Full block of '{}' turned off!", "已关闭“{}”的完全拦截！", "已關閉“{}”的完全攔截！"),
    ("Indisponível na versão de release.", "Not available in the release version.", "正式版中不可用。", "正式版中不可用。"),
    ("Anti-Burla desativado com sucesso (Modo Debug)!", "Anti-Bypass turned off (debug mode)!", "防绕过已关闭（调试模式）！", "防繞過已關閉（除錯模式）！"),
    ("Erro ao desativar Anti-Burla: {}", "Error turning off Anti-Bypass: {}", "关闭防绕过时出错：{}", "關閉防繞過時出錯：{}"),
    ("Item de quarentena APROVADO para execução.", "Quarantine item APPROVED to run.", "隔离项目已批准运行。", "隔離專案已批准執行。"),
    ("Falha ao salvar preferência de tema no banco.", "Failed to save the theme preference.", "保存主题偏好失败。", "儲存主題偏好失敗。"),
    ("Modo Anti-Burla está ativo! Desativar a proteção de loja dos launchers exige desativar o Anti-Burla primeiro.", "Anti-Bypass mode is on! Turning off the launcher store protection requires turning off Anti-Bypass first.", "防绕过模式已开启！关闭启动器商店保护前需要先关闭防绕过。", "防繞過模式已開啟！關閉啟動器商店保護前需要先關閉防繞過。"),
    ("Reação a burlas salva.", "Tampering reaction saved.", "绕过应对方式已保存。", "繞過應對方式已儲存。"),
    ("Assinatura da atualização inválida — pacote recusado.", "Invalid update signature — package refused.", "更新签名无效——已拒绝安装包。", "更新簽名無效——已拒絕安裝包。"),
    ("{} está na lista branca e num grupo de bloqueio ({}).", "{} is in a whitelist and in a block group ({}).", "{}同时在白名单和拦截分组中（{}）。", "{}同時在白名單和攔截分組中（{}）。"),
    ("{} está em duas listas brancas ({}).", "{} is in two whitelists ({}).", "{}在两个白名单中（{}）。", "{}在兩個白名單中（{}）。"),
    ("{} está em dois grupos de bloqueio com dias em comum ({}).", "{} is in two block groups with days in common ({}).", "{}在两个有重叠日期的拦截分组中（{}）。", "{}在兩個有重疊日期的攔截分組中（{}）。"),
    ("{} está na lista branca ({}), mas o \"Mostrar apenas\" do YouTube o esconde.", "{} is in the whitelist ({}), but YouTube \"Show only\" hides it.", "{}在白名单中（{}），但 YouTube 的“只显示”会隐藏它。", "{}在白名單中（{}），但 YouTube 的“只顯示”會隱藏它。"),
    ("O app '{}'", "The app '{}'", "应用“{}”", "應用“{}”"),
    ("O site '{}'", "The site '{}'", "网站“{}”", "網站“{}”"),
    ("O tipo do YouTube '{}'", "The YouTube type '{}'", "YouTube 类型“{}”", "YouTube 型別“{}”"),
    ("Conflito: {}", "Conflict: {}", "冲突：{}", "衝突：{}"),
    ("Banco de dados não foi inicializado!", "The database was not initialized!", "数据库尚未初始化！", "資料庫尚未初始化！"),
    ("Modo Anti-Burla está ativo! Não é possível desativar o filtro de jogos/launchers enquanto o Anti-Burla estiver ligado.", "Anti-Bypass mode is on! The games/launchers filter can't be turned off while Anti-Bypass is on.", "防绕过模式已开启！防绕过开启时无法关闭游戏/启动器过滤。", "防繞過模式已開啟！防繞過開啟時無法關閉遊戲/啟動器過濾。"),
    ("Modo Anti-Burla está ativo! A remoção da tag '{}' exige desativar o Anti-Burla primeiro.", "Anti-Bypass mode is on! Removing the tag '{}' requires turning off Anti-Bypass first.", "防绕过模式已开启！移除标签“{}”前需要先关闭防绕过。", "防繞過模式已開啟！移除標籤“{}”前需要先關閉防繞過。"),
    ("Modo Anti-Burla está ativo! A remoção de '{}' exige desativar o Anti-Burla primeiro.", "Anti-Bypass mode is on! Removing '{}' requires turning off Anti-Bypass first.", "防绕过模式已开启！移除“{}”前需要先关闭防绕过。", "防繞過模式已開啟！移除“{}”前需要先關閉防繞過。"),
    ("Modo Anti-Burla está ativo! Não é possível desligar o filtro +18 do Reddit.", "Anti-Bypass mode is on! The Reddit 18+ filter can't be turned off.", "防绕过模式已开启！无法关闭 Reddit 成人过滤。", "防繞過模式已開啟！無法關閉 Reddit 成人過濾。"),
    ("Modo Anti-Burla está ativo! Não é possível desligar o filtro +18 do X/Twitter.", "Anti-Bypass mode is on! The X/Twitter 18+ filter can't be turned off.", "防绕过模式已开启！无法关闭 X/Twitter 成人过滤。", "防繞過模式已開啟！無法關閉 X/Twitter 成人過濾。"),
    ("Modo Anti-Burla está ativo! Não é possível desligar o filtro {}.", "Anti-Bypass mode is on! The {} filter can't be turned off.", "防绕过模式已开启！无法关闭{}过滤。", "防繞過模式已開啟！無法關閉{}過濾。"),
    ("Shorts do YouTube", "YouTube Shorts", "YouTube Shorts", "YouTube Shorts"),
    ("Playables do YouTube", "YouTube Playables", "YouTube Playables", "YouTube Playables"),
    ("Modo Educacional do YouTube", "YouTube Educational Mode", "YouTube 教育模式", "YouTube 教育模式"),
    ("Barra Lateral do YouTube", "YouTube Sidebar", "YouTube 侧边栏", "YouTube 側邊欄"),
    ("Comentários do YouTube", "YouTube Comments", "YouTube 评论", "YouTube 評論"),
    ("Reels do Instagram", "Instagram Reels", "Instagram Reels", "Instagram Reels"),
    ("Feed do Instagram", "Instagram Feed", "Instagram 动态", "Instagram 動態"),
    ("Comentários do Instagram", "Instagram Comments", "Instagram 评论", "Instagram 評論"),
    ("Feed do TikTok", "TikTok Feed", "TikTok 动态", "TikTok 動態"),
    ("Feed do LinkedIn", "LinkedIn Feed", "LinkedIn 动态", "LinkedIn 動態"),
    ("Feed do Reddit", "Reddit Feed", "Reddit 动态", "Reddit 動態"),
    ("Comentários do Reddit", "Reddit Comments", "Reddit 评论", "Reddit 評論"),
    ("Feed do X/Twitter", "X/Twitter Feed", "X/Twitter 动态", "X/Twitter 動態"),
    ("Tendências do X/Twitter", "X/Twitter Trends", "X/Twitter 趋势", "X/Twitter 趨勢"),
    ("Bloquear Notificações", "Block Notifications", "屏蔽通知", "遮蔽通知"),
    ("Modo Anti-Burla está ativo! Não é possível desligar o 'Mostrar apenas' do YouTube.", "Anti-Bypass mode is on! YouTube 'Show only' can't be turned off.", "防绕过模式已开启！无法关闭 YouTube 的“只显示”。", "防繞過模式已開啟！無法關閉 YouTube 的“只顯示”。"),
    ("Modo Anti-Burla está ativo! Adicionar o tipo '{}' ao 'Mostrar apenas' exige desativar o Anti-Burla.", "Anti-Bypass mode is on! Adding the type '{}' to 'Show only' requires turning off Anti-Bypass.", "防绕过模式已开启！将类型“{}”加入“只显示”需要先关闭防绕过。", "防繞過模式已開啟！將型別“{}”加入“只顯示”需要先關閉防繞過。"),
    ("Modo Anti-Burla está ativo! Não é possível desligar ou afrouxar o filtro de conteúdo adulto.", "Anti-Bypass mode is on! The adult content filter can't be turned off or loosened.", "防绕过模式已开启！无法关闭或放宽成人内容过滤。", "防繞過模式已開啟！無法關閉或放寬成人內容過濾。"),
    ("No modo parental o filtro de conteúdo adulto fica sempre ligado.", "In parental mode the adult content filter is always on.", "家长模式下成人内容过滤始终开启。", "家長模式下成人內容過濾始終開啟。"),
    ("Mídia em Execução", "Media playing", "媒体播放中", "媒體播放中"),
    ("Áudio em reprodução: {}", "Audio playing: {}", "正在播放音频：{}", "正在播放音訊：{}"),
    ("Jogo '{}' em execução (AppID {})", "Game '{}' running (AppID {})", "游戏“{}”运行中（AppID {}）", "遊戲“{}”執行中（AppID {}）"),
    ("Jogo '{}' em foco", "Game '{}' in focus", "游戏“{}”在前台", "遊戲“{}”在前臺"),
    ("Jogo '{}' com janela aberta", "Game '{}' with an open window", "游戏“{}”窗口已打开", "遊戲“{}”視窗已開啟"),
    ("App '{}' em foco", "App '{}' in focus", "应用“{}”在前台", "應用“{}”在前臺"),
    ("App '{}' com janela aberta", "App '{}' with an open window", "应用“{}”窗口已打开", "應用“{}”視窗已開啟"),
    ("App '{}' em 2º plano", "App '{}' in the background", "应用“{}”在后台运行", "應用“{}”在後臺執行"),
    ("Reação inválida.", "Invalid reaction.", "无效的应对方式。", "無效的應對方式。"),
    ("Anti-Burla ativo: a penalidade por burla não pode ser desligada agora.", "Anti-Bypass on: the tampering penalty can't be turned off now.", "防绕过已开启：现在无法关闭绕过惩罚。", "防繞過已開啟：現在無法關閉繞過懲罰。"),
    ("Sessão '{}' em reprodução: {}", "Session '{}' playing: {}", "会话“{}”正在播放：{}", "會話“{}”正在播放：{}"),
    ("Sessão '{}' ativa via web/palavra '{}'", "Session '{}' active via web/word '{}'", "会话“{}”通过网页/关键词“{}”生效", "會話“{}”通過網頁/關鍵詞“{}”生效"),
    ("'{}' em reprodução: {}", "'{}' playing: {}", "“{}”正在播放：{}", "“{}”正在播放：{}"),
    ("Regra inativa no dia de hoje", "Rule inactive today", "规则今天不生效", "規則今天不生效"),
    ("{} • Bloqueado por Janela de Horário", "{} • Blocked by time window", "{} • 被时间段拦截", "{} • 被時間段攔截"),
    ("{} • Isento: {}", "{} • Exempt: {}", "{} • 豁免：{}", "{} • 豁免：{}"),
    ("Regra não encontrada.", "Rule not found.", "未找到规则。", "未找到規則。"),
    ("Modo Anti-Burla está ativo! Aumentos de cota são estritamente proibidos até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Quota increases are strictly forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前严禁增加配额。", "防繞過模式已開啟！關閉防繞過前嚴禁增加配額。"),
    ("Catraca ativa! Proibido aumentar a cota pelas próximas {}h. Você só pode reduzir.", "Ratchet on! Increasing the quota is forbidden for the next {}h. You can only reduce it.", "棘轮已开启！接下来 {} 小时内禁止增加配额，只能减少。", "棘輪已開啟！接下來 {} 小時內禁止增加配額，只能減少。"),
    ("Catraca ativa! Proibido afrouxar esta regra enquanto a catraca estiver trancada.", "Ratchet on! Loosening this rule is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止放宽此规则。", "棘輪已開啟！棘輪鎖定期間禁止放寬此規則。"),
    ("Catraca ativa! Proibido liberar tempo nos fins de semana para uma regra com bloqueio total.", "Ratchet on! Enabling weekend time on a fully blocked rule is forbidden.", "棘轮已开启！完全屏蔽的规则禁止开启周末额度。", "棘輪已開啟！完全遮蔽的規則禁止開啟週末額度。"),
    ("Catraca ativa! Proibido aumentar o tempo de fim de semana enquanto a catraca estiver trancada.", "Ratchet on! Increasing weekend time is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止增加周末时间。", "棘輪已開啟！棘輪鎖定期間禁止增加週末時間。"),
    ("Catraca ativa! Proibido remover dias ativos enquanto a catraca estiver trancada.", "Ratchet on! Removing active days is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止移除生效日期。", "棘輪已開啟！棘輪鎖定期間禁止移除生效日期。"),
    ("Catraca ativa! Proibido afrouxar a janela de horário enquanto a catraca estiver trancada.", "Ratchet on! Loosening the time window is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止放宽时间段限制。", "棘輪已開啟！棘輪鎖定期間禁止放寬時間段限制。"),
    ("Catraca ativa! Proibido remover apps ou sites de uma regra trancada.", "Ratchet on! Removing apps or sites from a locked rule is forbidden.", "棘轮已开启！禁止从已锁定的规则中移除应用或网站。", "棘輪已開啟！禁止從已鎖定的規則中移除應用或網站。"),
    ("Catraca ativa! Proibido desativar bloqueio total enquanto a catraca estiver trancada.", "Ratchet on! Disabling full block is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止关闭完全屏蔽。", "棘輪已開啟！棘輪鎖定期間禁止關閉完全遮蔽。"),
    ("Catraca ativa! Regras trancadas não podem ser removidas.", "Ratchet on! Locked rules can't be removed.", "棘轮已开启！已锁定的规则不能删除。", "棘輪已開啟！已鎖定的規則不能刪除。"),
    ("Catraca ativa! Proibido aumentar a cota de feriado enquanto a catraca estiver trancada.", "Ratchet on! Increasing holiday quota is forbidden while the ratchet is locked.", "棘轮已开启！棘轮锁定期间禁止增加节假日配额。", "棘輪已開啟！棘輪鎖定期間禁止增加節假日配額。"),
    ("Você não possui mais Tokens de Emergência neste mês!", "You have no emergency tokens left this month!", "本月已没有紧急令牌！", "本月已沒有緊急令牌！"),
    ("Trava de lazer obrigatória ativa! Aguarde o término da penalidade.", "Mandatory leisure lock is active! Wait for the penalty to finish.", "强制娱乐锁定中！请等待惩罚结束。", "強制娛樂鎖定中！請等待懲罰結束。"),
    ("Já existe uma hora extra de emergência ativa.", "An emergency extra hour is already active.", "已有生效中的紧急额外 1 小时。", "已有生效中的緊急額外 1 小時。"),
    ("Esta regra está em bloqueio total e não pode usar token de emergência.", "This rule is fully blocked and can't use an emergency token.", "此规则处于完全屏蔽状态，无法使用紧急令牌。", "此規則處於完全遮蔽狀態，無法使用緊急令牌。"),
    ("Regras do responsável não aceitam token de emergência.", "Guardian-managed rules don't accept emergency tokens.", "监护人规则不支持使用紧急令牌。", "監護人規則不支援使用緊急令牌。"),
    ("Modo Anti-Burla ativo! Só é possível renomear grupos até o Anti-Burla ser desativado.", "Anti-Bypass mode on! Groups can only be renamed until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前只能重命名分组。", "防繞過模式已開啟！關閉防繞過前只能重新命名分組。"),
    ("Modo Anti-Burla está ativo! Regras de bloqueio não podem ser removidas.", "Anti-Bypass mode is on! Block rules can't be removed.", "防绕过模式已开启！无法删除拦截规则。", "防繞過模式已開啟！無法刪除攔截規則。"),
    ("Modo Anti-Burla está ativo! O desbloqueio total é estritamente proibido até o Anti-Burla ser destravado.", "Anti-Bypass mode is on! Full unblocking is strictly forbidden until Anti-Bypass is unlocked.", "防绕过模式已开启！解锁防绕过前严禁完全解除拦截。", "防繞過模式已開啟！解鎖防繞過前嚴禁完全解除攔截。"),
    ("Modo Anti-Burla está ativo! Proibido afrouxar esta regra até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Loosening this rule is forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前禁止放宽此规则。", "防繞過模式已開啟！關閉防繞過前禁止放寬此規則。"),
    ("Modo Anti-Burla está ativo! Proibido liberar tempo nos fins de semana para uma regra com bloqueio total.", "Anti-Bypass mode is on! Enabling weekend time on a fully blocked rule is forbidden.", "防绕过模式已开启！完全屏蔽的规则禁止开启周末额度。", "防繞過模式已開啟！完全遮蔽的規則禁止開啟週末額度。"),
    ("Modo Anti-Burla está ativo! Proibido aumentar o tempo de fim de semana até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Increasing weekend time is forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前禁止增加周末时间。", "防繞過模式已開啟！關閉防繞過前禁止增加週末時間。"),
    ("Modo Anti-Burla está ativo! Proibido remover dias ativos até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Removing active days is forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前禁止移除生效日期。", "防繞過模式已開啟！關閉防繞過前禁止移除生效日期。"),
    ("Modo Anti-Burla está ativo! Proibido afrouxar a janela de horário até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Loosening the time window is forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前禁止放宽时间段限制。", "防繞過模式已開啟！關閉防繞過前禁止放寬時間段限制。"),
    ("Modo Anti-Burla está ativo! Proibido remover apps ou sites até a desativação do Anti-Burla.", "Anti-Bypass mode is on! Removing apps or sites is forbidden until Anti-Bypass is turned off.", "防绕过模式已开启！关闭防绕过前禁止移除应用或网站。", "防繞過模式已開啟！關閉防繞過前禁止移除應用或網站。"),
    ("Anti-Burla ativo: os textos do desafio não podem ser alterados agora.", "Anti-Bypass on: the challenge texts can't be changed now.", "防绕过已开启：现在无法修改挑战文字。", "防繞過已開啟：現在無法修改挑戰文字。"),
    ("Modo Nuke Ativo! O bloqueio permanecerá até o fim do cronômetro. Restam {} segundos.", "Nuke mode on! The lock stays until the timer ends. {} seconds left.", "Nuke 模式已开启！锁定将持续到计时结束。还剩 {} 秒。", "Nuke 模式已開啟！鎖定將持續到計時結束。還剩 {} 秒。"),
    ("Texto do desafio incorreto. O desafio exige digitação com 100% de precisão sem erros.", "Wrong challenge text. The challenge requires typing with 100% accuracy, no mistakes.", "挑战文字不正确。挑战要求 100% 准确、没有任何错误地输入。", "挑戰文字不正確。挑戰要求 100% 準確、沒有任何錯誤地輸入。"),
    ("Texto do desafio incorreto.", "Wrong challenge text.", "挑战文字不正确。", "挑戰文字不正確。"),
    ("Detecção Automática", "Automatic detection", "自动检测", "自動檢測"),
    ("Nenhuma distração ativa no momento", "No active distraction right now", "当前没有活跃的干扰", "當前沒有活躍的干擾"),
    ("Confraternização Universal", "New Year's Day", "元旦", "元旦"),
    ("Paixão de Cristo", "Good Friday", "耶稣受难日", "耶穌受難日"),
    ("Tiradentes", "Tiradentes Day", "蒂拉登特斯日", "蒂拉登特斯日"),
    ("Dia do Trabalho", "Labour Day", "劳动节", "勞動節"),
    ("Independência do Brasil", "Brazil's Independence Day", "巴西独立日", "巴西獨立日"),
    ("Nossa Senhora Aparecida", "Our Lady of Aparecida", "圣母显灵日", "聖母顯靈日"),
    ("Finados", "All Souls' Day", "万灵节", "萬靈節"),
    ("Proclamação da República", "Republic Day", "共和国宣言日", "共和國宣言日"),
    ("Dia da Consciência Negra", "Black Consciousness Day", "黑人意识日", "黑人意識日"),
    ("Natal", "Christmas", "圣诞节", "聖誕節"),
    ("Carnaval (segunda)", "Carnival (Monday)", "狂欢节（周一）", "狂歡節（週一）"),
    ("Carnaval (terça)", "Carnival (Tuesday)", "狂欢节（周二）", "狂歡節（週二）"),
    ("Corpus Christi", "Corpus Christi", "基督圣体节", "基督聖體節"),
    ("Data inválida: {}", "Invalid date: {}", "日期无效：{}", "日期無效：{}"),
    ("Modo Anti-Burla está ativo! Adicionar o feriado {} exige desativar o Anti-Burla.", "Anti-Bypass mode is on! Adding the holiday {} requires turning off Anti-Bypass.", "防绕过模式已开启！添加节假日 {} 需要先关闭防绕过。", "防繞過模式已開啟！新增節假日 {} 需要先關閉防繞過。"),
    ("Modo Anti-Burla está ativo! Aumentar a cota de feriado exige desativar o Anti-Burla.", "Anti-Bypass mode is on! Increasing the holiday quota requires turning off Anti-Bypass.", "防绕过模式已开启！增加节假日配额需要先关闭防绕过。", "防繞過模式已開啟！增加節假日配額需要先關閉防繞過。"),
    ("Relógio do sistema {} em {}", "System clock {} by {}", "系统时钟{}了 {}", "系統時鐘{}了 {}"),
    ("adiantado", "moved forward", "调快", "調快"),
    ("atrasado", "moved back", "调慢", "調慢"),
    ("Relógio voltou {} desde a última sessão", "Clock went back {} since the last session", "时钟自上次会话以来倒退了 {}", "時鐘自上次會話以來倒退了 {}"),
    ("Relógio do sistema difere da hora da internet em {}", "System clock differs from internet time by {}", "系统时钟与网络时间相差 {}", "系統時鐘與網路時間相差 {}"),
    ("Anti-Burla desligado sem o desafio", "Anti-Bypass turned off without the challenge", "未完成挑战就关闭了防绕过", "未完成挑戰就關閉了防繞過"),
    ("Configuração protegida alterada ({})", "Protected setting changed ({})", "受保护的设置被修改（{}）", "受保護的設定被修改（{}）"),
    ("Regra '{}' apagada", "Rule '{}' deleted", "规则“{}”被删除", "規則“{}”被刪除"),
    ("Regra '{}' afrouxada", "Rule '{}' loosened", "规则“{}”被放宽", "規則“{}”被放寬"),
    ("Lista branca '{}' criada", "Whitelist '{}' created", "白名单“{}”被创建", "白名單“{}”被建立"),
    ("Lista branca '{}' alterada", "Whitelist '{}' changed", "白名单“{}”被修改", "白名單“{}”被修改"),
    ("Tempo de uso de hoje apagado", "Today's usage time deleted", "今天的使用时间被删除", "今天的使用時間被刪除"),
    ("Tokens de emergência alterados", "Emergency tokens changed", "紧急令牌被修改", "緊急令牌被修改"),
    ("Filtros de conteúdo afrouxados", "Content filters loosened", "内容过滤被放宽", "內容過濾被放寬"),
    ("Filtro de conteúdo adulto afrouxado", "Adult content filter loosened", "成人内容过滤被放宽", "成人內容過濾被放寬"),
    ("Filtro de conteúdo adulto apagado", "Adult content filter deleted", "成人内容过滤被删除", "成人內容過濾被刪除"),
    ("Bloqueio da guia anônima desligado", "Incognito block turned off", "无痕模式禁用被关闭", "無痕模式停用被關閉"),
    ("Bloqueio do modo convidado desligado", "Guest mode block turned off", "访客模式禁用被关闭", "訪客模式停用被關閉"),
    ("Tipos personalizados do YouTube adicionados", "Custom YouTube types added", "添加了自定义 YouTube 类型", "添加了自定義 YouTube 型別"),
    ("Feriado adicionado", "Holiday added", "添加了节假日", "添加了節假日"),
    ("Cota de feriado aumentada", "Holiday quota increased", "节假日配额被增加", "節假日配額被增加"),
    ("Penalidade por burla desligada", "Tampering penalty turned off", "绕过惩罚被关闭", "繞過懲罰被關閉"),
    ("Penalidade encerrada antes da hora", "Penalty ended early", "惩罚被提前结束", "懲罰被提前結束"),
    ("Texto do desafio trocado por um texto fora da lista", "Challenge text replaced by a text outside the list", "挑战文字被替换为列表之外的文字", "挑戰文字被替換為列表之外的文字"),
    ("Banco de dados do Chronos apagado", "Chronos database deleted", "Chronos 数据库被删除", "Chronos 資料庫被刪除"),
    ("Banco de dados ilegível: {}", "Unreadable database: {}", "数据库无法读取：{}", "資料庫無法讀取：{}"),
    ("{} apagado ou alterado; restaurado", "{} deleted or changed; restored", "{} 被删除或修改；已恢复", "{} 被刪除或修改；已恢復"),
    ("Serviço do Chronos estava {}/{}; religado", "Chronos service was {}/{}; restarted", "Chronos 服务状态为 {}/{}；已重新启动", "Chronos 服務狀態為 {}/{}；已重新啟動"),
    ("Tentativa de encerrar o Modo Nuke antes da hora", "Attempt to end Nuke mode early", "试图提前结束 Nuke 模式", "試圖提前結束 Nuke 模式"),
    ("Modo Nuke ativo por mais {} min.", "Nuke mode on for {} more min.", "Nuke 模式还将持续 {} 分钟。", "Nuke 模式還將持續 {} 分鐘。"),
    ("Anti-Burla ativo: o Chronos não pode ser desinstalado agora.", "Anti-Bypass on: Chronos can't be uninstalled now.", "防绕过已开启：现在无法卸载 Chronos。", "防繞過已開啟：現在無法解除安裝 Chronos。"),
    ("Educacional", "Educational", "教育", "教育"),
    ("Ciência e Tecnologia", "Science & Technology", "科学与技术", "科學與技術"),
    ("Tutoriais", "Tutorials", "教程", "教程"),
    ("Música", "Music", "音乐", "音樂"),
    ("Podcasts", "Podcasts", "播客", "播客"),
    ("Modo Anti-Burla está ativo! Adicionar canais ou palavras ao tipo '{}' exige desativar o Anti-Burla.", "Anti-Bypass mode is on! Adding channels or words to the type '{}' requires turning off Anti-Bypass.", "防绕过模式已开启！向类型“{}”添加频道或关键词需要先关闭防绕过。", "防繞過模式已開啟！向型別“{}”新增頻道或關鍵詞需要先關閉防繞過。"),
    ("Filtro de Conteúdo Adulto", "Adult Content Filter", "成人内容过滤", "成人內容過濾"),
    ("Limite de Tempo Esgotado", "Time Limit Reached", "时间已用完", "時間已用完"),
    ("Bloqueio Total", "Full Block", "完全屏蔽", "完全遮蔽"),
    ("está em bloqueio total.", "is fully blocked.", "处于完全屏蔽状态。", "處於完全遮蔽狀態。"),
    ("Conteúdo Adulto Bloqueado", "Adult Content Blocked", "已拦截成人内容", "已攔截成人內容"),
    ("Conteúdo de Jogo Bloqueado", "Game Content Blocked", "已拦截游戏内容", "已攔截遊戲內容"),
    ("Site Indisponível", "Site Unavailable", "网站不可用", "網站不可用"),
    ("Filtro de Conteúdo (Steam API / Launchers)", "Content filter (Steam API / launchers)", "内容过滤（Steam API / 启动器）", "內容過濾（Steam API / 啟動器）"),
    ("Esta página foi bloqueada pelo filtro de conteúdo adulto:", "This page was blocked by the adult content filter:", "此页面已被成人内容过滤拦截：", "此頁面已被成人內容過濾攔截："),
    ("Conteúdo adulto bloqueado ({})", "Adult content blocked ({})", "已拦截成人内容（{}）", "已攔截成人內容（{}）"),
    ("Conteúdo adulto", "Adult content", "成人内容", "成人內容"),
    ("(loja, página do jogo, guias, discussões ou artworks) foi bloqueado:", "(store, game page, guides, discussions or artwork) was blocked:", "（商店、游戏页面、指南、讨论或艺术作品）已被拦截：", "（商店、遊戲頁面、指南、討論或藝術作品）已被攔截："),
    ("O conteúdo", "The content", "内容", "內容"),
    ("não está disponível pois o seu tempo de tela diário acabou.", "is not available because your daily screen time is over.", "不可用，因为你今天的屏幕时间已用完。", "不可用，因為你今天的螢幕時間已用完。"),
    ("O site", "The site", "网站", "網站"),
    ("Status de segurança:", "Security status:", "安全状态：", "安全狀態："),
    ("Bloqueio Ativo pelo Chronos", "Blocked by Chronos", "Chronos 拦截中", "Chronos 攔截中"),
    ("Tempo de tela diário:", "Daily screen time:", "每日屏幕时间：", "每日螢幕時間："),
    ("Próxima liberação:", "Next release:", "下次解除：", "下次解除："),
    ("Amanhã à meia-noite (00:00)", "Tomorrow at midnight (00:00)", "明天午夜（00:00）", "明天午夜（00:00）"),
    ("Tokens de emergência não liberam conteúdo adulto. Se esta página foi bloqueada por engano, adicione-a às", "Emergency tokens don't unlock adult content. If this page was blocked by mistake, add it to the", "紧急令牌不能解锁成人内容。如果此页面被误拦截，请将其添加到", "緊急令牌不能解鎖成人內容。如果此頁面被誤攔截，請將其新增到"),
    ("Exceções", "Exceptions", "例外", "例外"),
    ("do Filtro de Conteúdo Adulto (Anti-Burla deve estar desativado).", "of the Adult Content Filter (Anti-Bypass must be off).", "（成人内容过滤，需关闭防绕过）。", "（成人內容過濾，需關閉防繞過）。"),
    ("Para liberar este conteúdo, remova a tag ou nome correspondente nas configurações de", "To allow this content, remove the matching tag or name in the settings of", "要允许此内容，请在以下设置中移除对应的标签或名称：", "要允許此內容，請在以下設定中移除對應的標籤或名稱："),
    ("(Anti-Burla deve estar desativado).", "(Anti-Bypass must be off).", "（需关闭防绕过）。", "（需關閉防繞過）。"),
    ("Launchers & Jogos", "Launchers & Games", "启动器与游戏", "啟動器與遊戲"),
    ("token(s)", "token(s)", "个令牌", "個令牌"),
    ("de emergência disponíveis este mês.", "of emergency available this month.", "本月可用的紧急令牌。", "本月可用的緊急令牌。"),
    ("Você possui", "You have", "你还有", "你還有"),
    ("Usar Token de Emergência (+1h)", "Use emergency token (+1h)", "使用紧急令牌（+1 小时）", "使用緊急令牌（+1 小時）"),
    ("Nenhum token de emergência restante para este mês.", "No emergency tokens left this month.", "本月没有剩余的紧急令牌。", "本月沒有剩餘的緊急令牌。"),
    ("Acesso Bloqueado pelo Chronos", "Access blocked by Chronos", "已被 Chronos 拦截", "已被 Chronos 攔截"),
    ("Página bloqueada pelo Chronos", "Page blocked by Chronos", "页面已被 Chronos 拦截", "頁面已被 Chronos 攔截"),
    ("Voltar", "Back", "返回", "返回"),
    ("Imagens +18 bloqueadas pelo Chronos", "18+ images blocked by Chronos", "成人图片已被 Chronos 拦截", "成人圖片已被 Chronos 攔截"),
    ("Post +18 bloqueado pelo Chronos", "18+ post blocked by Chronos", "成人帖子已被 Chronos 拦截", "成人帖子已被 Chronos 攔截"),
    ("Comunidade +18 bloqueada pelo Chronos", "18+ community blocked by Chronos", "成人社区已被 Chronos 拦截", "成人社群已被 Chronos 攔截"),
    ("Perfil +18 bloqueado pelo Chronos", "18+ profile blocked by Chronos", "成人账号已被 Chronos 拦截", "成人賬號已被 Chronos 攔截"),
    ("Subreddit +18 bloqueado pelo Chronos", "18+ subreddit blocked by Chronos", "成人版块已被 Chronos 拦截", "成人版塊已被 Chronos 攔截"),
    ("Filtro de launcher ativo", "Launcher filter on", "启动器过滤已开启", "啟動器過濾已開啟"),
    ("Conteúdo bloqueado por filtro de launcher", "Content blocked by the launcher filter", "内容已被启动器过滤拦截", "內容已被啟動器過濾攔截"),
    ("Antes de liberar a guia anônima, permita a extensão Chronos no modo anônimo.", "Before allowing incognito, allow the Chronos extension in incognito.", "在允许无痕模式之前，请先允许 Chronos 扩展在无痕模式下运行。", "在允許無痕模式之前，請先允許 Chronos 擴充套件在無痕模式下執行。"),
    ("A guia anônima foi liberada por 3 minutos para você permitir a extensão nela. Reabra o navegador, abra chrome://extensions, clique em \"Detalhes\" na extensão Chronos e ligue \"Permitir no modo anônimo\" (em cada navegador). Se não ligar a tempo, ou se desligar depois, o Chronos volta a bloquear a guia anônima.", "Incognito was allowed for 3 minutes so you can allow the extension there. Reopen the browser, open chrome://extensions, click \"Details\" on the Chronos extension and turn on \"Allow in Incognito\" (in each browser). If you don't turn it on in time, or turn it off later, Chronos blocks incognito again.", "无痕模式已允许 3 分钟，以便你允许扩展在其中运行。重新打开浏览器，打开 chrome://extensions，在 Chronos 扩展上点击“详情”，并开启“在无痕模式下启用”（每个浏览器都要）。如果没有及时开启，或之后又关闭，Chronos 会再次禁用无痕模式。", "無痕模式已允許 3 分鐘，以便你允許擴充套件在其中執行。重新開啟瀏覽器，開啟 chrome://extensions，在 Chronos 擴充套件上點選“詳情”，並開啟“在無痕模式下啟用”（每個瀏覽器都要）。如果沒有及時開啟，或之後又關閉，Chronos 會再次停用無痕模式。"),
    ("Cada texto precisa ter pelo menos {} caracteres (\"{}…\" é curto demais).", "Each text needs at least {} characters (\"{}…\" is too short).", "每段文字至少需要 {} 个字符（“{}…”太短）。", "每段文字至少需要 {} 個字元（“{}…”太短）。"),
    ("Textos do desafio salvos.", "Challenge texts saved.", "挑战文字已保存。", "挑戰文字已儲存。"),
    ("Eu reconheço plenamente que alterar meus limites agora é uma tentativa de ceder à procrastinação. Meus objetivos a longo prazo dependem da minha disciplina e consistência diária. Eu escolho manter o foco e cumprir minhas metas acima de qualquer distração passageira.", "I fully recognize that changing my limits now is an attempt to give in to procrastination. My long-term goals depend on my discipline and daily consistency. I choose to stay focused and meet my goals above any passing distraction.", "我完全承认，现在修改我的限制是在向拖延屈服。我的长期目标取决于我每天的自律和坚持。我选择保持专注，把实现目标放在任何短暂的干扰之上，绝不轻易放弃自己定下的计划。", "我完全承認，現在修改我的限制是在向拖延屈服。我的長期目標取決於我每天的自律和堅持。我選擇保持專注，把實現目標放在任何短暫的干擾之上，絕不輕易放棄自己定下的計劃。"),
    ("Eu sei que a vontade de liberar agora vai passar em poucos minutos. Cada vez que eu resisto, fica mais fácil resistir de novo. Eu prefiro o orgulho de ter cumprido o meu plano do que o alívio rápido de uma distração que eu mesmo decidi evitar.", "I know the urge to unlock now will pass in a few minutes. Every time I resist, it gets easier to resist again. I prefer the pride of having followed my plan to the quick relief of a distraction I decided to avoid myself.", "我知道现在想解锁的冲动几分钟后就会过去。每一次抵抗，下一次都会更容易。比起一时放松去做自己决定避开的事，我更愿意为坚持完成自己的计划而感到自豪和满足。", "我知道現在想解鎖的衝動幾分鐘後就會過去。每一次抵抗，下一次都會更容易。比起一時放鬆去做自己決定避開的事，我更願意為堅持完成自己的計劃而感到自豪和滿足。"),
    ("Os limites que eu configurei foram escolhidos com a cabeça fria, pensando no meu futuro. Desfazer esses limites num momento de impulso seria trair a pessoa que eu quero ser. Eu vou respirar fundo, voltar para a minha tarefa e terminar o que comecei.", "The limits I set were chosen with a clear head, thinking about my future. Undoing them in a moment of impulse would betray the person I want to be. I will take a deep breath, go back to my task and finish what I started.", "我设定的这些限制是在头脑清醒、为未来着想时决定的。在一时冲动下撤销它们，就是背叛我想成为的那个人。我会深呼吸，回到我的任务上，把已经开始的事情好好完成。", "我設定的這些限制是在頭腦清醒、為未來著想時決定的。在一時衝動下撤銷它們，就是背叛我想成為的那個人。我會深呼吸，回到我的任務上，把已經開始的事情好好完成。"),
    ("Tempo é o recurso mais valioso que eu tenho e não volta. Se eu liberar agora, vou trocar horas de progresso por alguns minutos de distração. Eu reconheço esse impulso, aceito que ele existe e mesmo assim escolho manter o meu compromisso com o foco.", "Time is the most valuable resource I have and it does not come back. If I unlock now, I will trade hours of progress for a few minutes of distraction. I recognize this impulse, accept that it exists and still choose to keep my commitment to focus.", "时间是我最宝贵的资源，一去不复返。如果现在解锁，我就是在用几个小时的进步换取几分钟的分心。我认识到这种冲动，接受它的存在，但仍然选择坚守我对专注的承诺，继续认真努力。", "時間是我最寶貴的資源，一去不復返。如果現在解鎖，我就是在用幾個小時的進步換取幾分鐘的分心。我認識到這種衝動，接受它的存在，但仍然選擇堅守我對專注的承諾，繼續認真努力。"),
    ("Backup exportado para '{}'.", "Backup exported to '{}'.", "备份已导出至“{}”。", "備份已匯出至「{}」。"),
    ("Backup importado: {} regra(s), {} grupo(s), {} preferência(s).", "Backup imported: {} rule(s), {} group(s), {} setting(s).", "已导入备份：{} 条规则、{} 个分组、{} 项设置。", "已匯入備份：{} 條規則、{} 個分組、{} 項設定。"),
    ("Informe o caminho do arquivo de backup.", "Enter the backup file path.", "请输入备份文件路径。", "請輸入備份檔案路徑。"),
    ("Modo Anti-Burla está ativo! Desative o Anti-Burla antes de importar configurações.", "Anti-Bypass mode is on! Turn off Anti-Bypass before importing settings.", "防绕过模式已开启！导入设置前请先关闭防绕过。", "防繞過模式已開啟！匯入設定前請先關閉防繞過。"),
    ("Não foi possível ler o arquivo de backup: {}", "Couldn't read the backup file: {}", "无法读取备份文件：{}", "無法讀取備份檔案：{}"),
    ("Arquivo de backup inválido: formato desconhecido.", "Invalid backup file: unknown format.", "无效的备份文件：未知格式。", "無效的備份檔案：未知格式。"),
    ("Arquivo de backup inválido: regra sem identificador ou nome.", "Invalid backup file: rule missing id or name.", "无效的备份文件：规则缺少标识符或名称。", "無效的備份檔案：規則缺少識別符號或名稱。"),
    ("Arquivo de backup inválido: grupo de lista branca sem identificador ou nome.", "Invalid backup file: allowlist group missing id or name.", "无效的备份文件：白名单分组缺少标识符或名称。", "無效的備份檔案：白名單分組缺少識別符號或名稱。"),
    ("Arquivo de backup inválido: {}", "Invalid backup file: {}", "无效的备份文件：{}", "無效的備份檔案：{}"),
    ("Versão de backup não suportada: {}.", "Unsupported backup version: {}.", "不支持的备份版本：{}。", "不支援的備份版本：{}。"),
    ("Erro ao criar pasta de backup: {}", "Error creating backup folder: {}", "创建备份文件夹出错：{}", "建立備份資料夾出錯：{}"),
    ("Erro ao criar pasta de destino: {}", "Error creating destination folder: {}", "创建目标文件夹出错：{}", "建立目標資料夾出錯：{}"),
    ("Erro ao consultar histórico: {}", "Error querying history: {}", "查询历史记录出错：{}", "查詢歷史記錄出錯：{}"),
    ("Erro ao ler histórico: {}", "Error reading history: {}", "读取历史记录出错：{}", "讀取歷史記錄出錯：{}"),
    ("Erro ao processar linha de histórico: {}", "Error processing history row: {}", "处理历史记录行出错：{}", "處理歷史記錄列出錯：{}"),
    ("Erro ao salvar arquivo CSV: {}", "Error saving CSV file: {}", "保存 CSV 文件出错：{}", "儲存 CSV 檔案出錯：{}"),
    ("Erro ao finalizar arquivo CSV: {}", "Error finalizing CSV file: {}", "完成 CSV 文件出错：{}", "完成 CSV 檔案出錯：{}"),
    ("Histórico exportado para '{}'.", "History exported to '{}'.", "历史记录已导出至“{}”。", "歷史記錄已匯出至「{}」。"),
    ("Erro ao gerar arquivo de backup: {}", "Error generating backup file: {}", "生成备份文件出错：{}", "產生備份檔案出錯：{}"),
    ("Erro ao salvar arquivo de backup: {}", "Error saving backup file: {}", "保存备份文件出错：{}", "儲存備份檔案出錯：{}"),
    ("Erro ao importar backup: {}", "Error importing backup: {}", "导入备份出错：{}", "匯入備份出錯：{}"),
    ("Conteúdo ocultado", "Content hidden", "内容已隐藏", "內容已隱藏"),
    ("Super+Q fecha a janela · Alt+Tab troca", "Super+Q closes window · Alt+Tab switches", "Super+Q 关闭窗口 · Alt+Tab 切換", "Super+Q 關閉視窗 · Alt+Tab 切換"),
    ("Tentativas hoje:", "Attempts today:", "今日尝试：", "今日嘗試："),
    ("Você tentou abrir {} {}× hoje", "You tried to open {} {}× today", "你今天已尝试打开 {} {} 次", "你今天已嘗試開啟 {} {} 次"),
    ("Modo Anti-Burla ativo! Reduzir ou desligar o respiro antes de abrir é proibido até o Anti-Burla ser desativado.", "Anti-Bypass mode is active! Reducing or disabling the breath pause before opening is prohibited until Anti-Bypass is disabled.", "防绕过模式已开启！在关闭防绕过之前，禁止缩短或关闭打开前的呼吸暂停。", "防繞過模式已開啟！在關閉防繞過之前，禁止縮短或關閉開啟前的呼吸暫停。"),
    ("Modo Anti-Burla ativo! Aplicar um respiro menor que o de uma regra existente é proibido.", "Anti-Bypass mode is active! Applying a shorter breath pause than an existing rule is prohibited.", "防绕过模式已开启！禁止应用比现有规则更短的呼吸暂停。", "防繞過模式已開啟！禁止套用比現有規則更短的呼吸暫停。"),
    ("Esconder sem contagem", "Hide when nothing is counted", "无计时时隐藏", "無計時時隱藏"),
    ("APARÊNCIA & IDIOMA", "APPEARANCE & LANGUAGE", "外观与语言", "外觀與語言"),
    ("Tema", "Theme", "主题", "主題"),
    ("Escuro", "Dark", "深色", "深色"),
    ("Claro", "Light", "浅色", "淺色"),
    ("Sistema", "System", "跟随系统", "跟隨系統"),
    ("Estilo", "Style", "风格", "風格"),
    ("Idioma", "Language", "语言", "語言"),
    ("Alto Contraste", "High Contrast", "高对比度", "高對比度"),
    ("Mostrar apenas estes tipos", "Show only these types", "仅显示这些类型", "僅顯示這些類型"),
    ("Escolha ao menos um tipo antes.", "Pick at least one type first.", "请先至少选择一种类型。", "請先至少選擇一種類型。"),
    ("CONTEÚDO ADULTO", "ADULT CONTENT", "成人内容", "成人內容"),
    ("Modo parental: filtro sempre ligado", "Parental mode: filter always on", "家长模式：过滤始终开启", "家長模式：過濾始終開啟"),
    ("Ativar filtro +18", "Enable 18+ filter", "启用 18+ 过滤", "啟用 18+ 過濾"),
    ("Lista de sites adultos", "Adult sites list", "成人网站列表", "成人網站列表"),
    ("SafeSearch forçado", "Forced SafeSearch", "强制安全搜索", "強制安全搜尋"),
    ("IA de imagens local", "Local image AI", "本地图片 AI", "本地圖片 AI"),
    ("IA de tela inteira", "Whole-screen image AI", "全屏图片 AI", "全螢幕圖片 AI"),
    ("IA na tela inteira não suportada neste compositor.", "Whole-screen AI not supported on this compositor.", "当前合成器不支持全屏 AI。", "目前合成器不支援全螢幕 AI。"),
    ("Modo IA tela", "Screen AI mode", "全屏 AI 模式", "全螢幕 AI 模式"),
    ("Cobrir tela", "Cover screen", "遮盖屏幕", "遮蓋螢幕"),
    ("Censurar imagem", "Censor image", "遮挡图片", "遮擋圖片"),
    ("Sensibilidade", "Sensitivity", "灵敏度", "靈敏度"),
    ("Só explícito", "Explicit only", "仅露骨内容", "僅露骨內容"),
    ("Equilibrado", "Balanced", "均衡", "均衡"),
    ("Rigoroso", "Strict", "严格", "嚴格"),
    ("Registrar tentativas", "Log attempts", "记录尝试", "記錄嘗試"),
    ("PROTEÇÃO & EXTENSÕES", "PROTECTION & EXTENSIONS", "保护与扩展", "保護與擴充套件"),
    ("Ao detectar burla", "On tampering", "检测到绕过时", "檢測到繞過時"),
    ("Restaurar e registrar", "Restore and log", "恢复并记录", "恢復並記錄"),
    ("Bloquear tudo até 00:00", "Block all until 00:00", "全部屏蔽至 00:00", "全部遮蔽至 00:00"),
    ("Atualizar extensões automaticamente", "Auto-update extensions", "自动更新扩展", "自動更新擴充套件"),
    ("Anti-Burla ativo: afrouxar esta opção está bloqueado.", "Anti-Bypass on: loosening this option is locked.", "防绕过已开启：无法放宽此选项。", "防繞過已開啟：無法放寬此選項。"),
    ("Tocando em 2º plano: {}", "Playing in background: {}", "后台播放中：{}", "後臺播放中：{}"),
    ("Pílula em segundo plano", "Background pill", "后台胶囊", "後臺膠囊"),
    ("Esconder em tela cheia ao compartilhar", "Hide in fullscreen when sharing", "全屏共享时隐藏", "全螢幕共享時隱藏"),
    ("Configuração de tons de cinza salva.", "Grayscale settings saved.", "灰度设置已保存。", "灰階設定已儲存。"),
    ("Falha ao salvar configuração de tons de cinza.", "Failed to save grayscale settings.", "保存灰度设置失败。", "儲存灰階設定失敗。"),
    ("Modo Anti-Burla está ativo! Não é possível desligar os tons de cinza.", "Anti-Bypass mode is on! Cannot turn off grayscale.", "防绕过模式已开启！无法关闭灰度模式。", "防繞過模式已開啟！無法關閉灰階模式。"),
    ("Modo Anti-Burla está ativo! Não é possível trocar de modo manual para agendado.", "Anti-Bypass mode is on! Cannot switch from manual to scheduled mode.", "防绕过模式已开启！无法从手动模式切换为定时模式。", "防繞過模式已開啟！無法從手動模式切換為定時模式。"),
    ("Modo Anti-Burla está ativo! Não é possível reduzir o alcance dos tons de cinza.", "Anti-Bypass mode is on! Cannot narrow the grayscale scope.", "防绕过模式已开启！无法缩小灰度作用范围。", "防繞過模式已開啟！無法縮小灰階作用範圍。"),
    ("Modo Anti-Burla está ativo! Não é possível atrasar o horário da hora de desacelerar.", "Anti-Bypass mode is on! Cannot delay the wind-down time.", "防绕过模式已开启！无法推迟放松时间。", "防繞過模式已開啟！無法延後放鬆時間。"),
    ("Modo Anti-Burla está ativo! Não é possível reduzir a duração da transição.", "Anti-Bypass mode is on! Cannot shorten the transition duration.", "防绕过模式已开启！无法缩短过渡时长。", "防繞過模式已開啟！無法縮短過渡時長。"),
    ("Modo Anti-Burla está ativo! Não é possível encurtar o período dos tons de cinza.", "Anti-Bypass mode is on! Cannot shorten the grayscale period.", "防绕过模式已开启！无法缩短灰度时段。", "防繞過模式已開啟！無法縮短灰階時段。"),
    ("Tons de cinza afrouxados", "Grayscale loosened", "灰度限制被放宽", "灰階限制被放寬"),
    ("Troca de janelas em rajada para burlar a censura ({} trocas em {}s)", "Rapid window switching to bypass censorship ({} switches in {}s)", "快速切换窗口以绕过遮挡（{} 次切换 / {} 秒）", "快速切換視窗以繞過遮擋（{} 次切換 / {} 秒）"),
    ("Modo Foco (Pomodoro)", "Focus Mode (Pomodoro)", "专注模式（番茄钟）", "專注模式（番茄鐘）"),
    ("fica bloqueado até o fim do foco.", "is blocked until focus ends.", "在专注结束前已被拦截。", "在專注結束前已被攔截。"),
    ("(fim do foco)", "(end of focus)", "（专注结束）", "（專注結束）"),
    ("Fim do foco", "End of focus", "专注结束", "專注結束"),
    ("Durante o Modo Foco (Pomodoro), tokens de emergência não liberam este site.", "During Focus Mode (Pomodoro), emergency tokens do not unlock this site.", "在专注模式（番茄钟）期间，紧急令牌无法解锁此网站。", "在專注模式（番茄鐘）期間，緊急令牌無法解鎖此網站。"),
    (
        "O Chronos está gravando outros dados agora. Tente de novo em alguns segundos.",
        "Chronos is saving other data right now. Try again in a few seconds.",
        "Chronos 正在保存其他数据，请几秒后再试。",
        "Chronos 正在儲存其他資料，請幾秒後再試。",
    ),
];

fn pick(e: &(&'static str, &'static str, &'static str, &'static str), lang: &str) -> &'static str {
    match lang {
        "en-US" => e.1,
        "zh-Hans" => e.2,
        "zh-Hant" => e.3,
        _ => e.0,
    }
}

/// Current app language (pt-BR when the database is not open).
pub fn current_lang() -> String {
    if crate::db::try_get_conn().is_none() {
        return "pt-BR".to_string();
    }
    crate::db::get_primary_language()
}

/// Exact translation of a whole text (or the text itself).
pub fn tr_exact_in(text: &str, lang: &str) -> String {
    let t = text.trim();
    ENTRIES
        .iter()
        .find(|e| e.0 == t)
        .map(|e| text.replacen(t, pick(e, lang), 1))
        .unwrap_or_else(|| text.to_string())
}

/// Matches `template` (with `{}` parts) inside `msg`; returns (start, end, captures).
fn match_template(msg: &str, template: &str, from: usize) -> Option<(usize, usize, Vec<String>)> {
    let parts: Vec<&str> = template.split("{}").collect();
    let first = parts[0];
    let start = if first.is_empty() { from } else { from + msg.get(from..)?.find(first)? };
    let mut pos = start + first.len();
    let mut caps = Vec::new();
    for (i, lit) in parts.iter().enumerate().skip(1) {
        let last = i == parts.len() - 1;
        if lit.is_empty() {
            if last {
                // Trailing placeholder: up to the end of the sentence/list item.
                let end = msg[pos..].find("; ").map(|o| pos + o).unwrap_or(msg.len());
                caps.push(msg[pos..end].to_string());
                pos = end;
            } else {
                return None;
            }
        } else {
            let o = msg.get(pos..)?.find(lit)?;
            caps.push(msg[pos..pos + o].to_string());
            pos += o + lit.len();
        }
    }
    if first.is_empty() && caps.first().is_some_and(|c| c.is_empty()) {
        return None;
    }
    Some((start, pos, caps))
}

/// Translates a message (whole texts, templates with variable parts, list items).
pub fn tr_msg_in(msg: &str, lang: &str) -> String {
    if lang == "pt-BR" || msg.is_empty() {
        return msg.to_string();
    }
    let exact = tr_exact_in(msg, lang);
    if exact != msg {
        return exact;
    }
    let mut out = msg.to_string();
    let mut templates: Vec<&(&str, &str, &str, &str)> = ENTRIES.iter().filter(|e| e.0.contains("{}")).collect();
    templates.sort_by_key(|e| std::cmp::Reverse(e.0.len()));
    for e in templates {
        let mut from = 0;
        while let Some((s, end, caps)) = match_template(&out, e.0, from) {
            let mut rendered = pick(e, lang).to_string();
            for c in caps {
                let c = tr_exact_in(&c, lang);
                rendered = rendered.replacen("{}", &c, 1);
            }
            out.replace_range(s..end, &rendered);
            from = s + rendered.len();
            if from >= out.len() {
                break;
            }
        }
    }
    // List items joined with "; " (vault violations, ...).
    if out.contains("; ") {
        out = out.split("; ").map(|p| tr_exact_in(p, lang)).collect::<Vec<_>>().join("; ");
    }
    out
}

pub fn tr_msg(msg: &str) -> String {
    tr_msg_in(msg, &current_lang())
}

/// Translates the known fixed texts inside an HTML page (block pages).
/// Single words translated only as whole messages (desktop pill labels): replacing
/// them inside block-page sentences ("Bloqueado pelo filtro…") would mix languages.
const EXACT_ONLY: &[&str] = &[
    "Bloqueado",
    "Filtros",
    "Monitorando",
    "navegador",
    "Opacidade",
    "Tamanho",
    "Removido",
    "Adicionado",
    "Claro",
    "Escuro",
    "Sistema",
    "Estilo",
    "Idioma",
    "Tema",
    "Sensibilidade",
    "Equilibrado",
    "Rigoroso",
];

pub fn localize_html_in(html: &str, lang: &str) -> String {
    if lang == "pt-BR" {
        return html.to_string();
    }
    let mut fixed: Vec<&(&str, &str, &str, &str)> = ENTRIES
        .iter()
        .filter(|e| !e.0.contains("{}") && e.0.chars().count() >= 6 && !EXACT_ONLY.contains(&e.0))
        .collect();
    fixed.sort_by_key(|e| std::cmp::Reverse(e.0.len()));
    let mut out = html.to_string();
    for e in fixed {
        if out.contains(e.0) {
            out = out.replace(e.0, pick(e, lang));
        }
    }
    let lang_attr = match lang {
        "en-US" => "en",
        "zh-Hans" => "zh-Hans",
        "zh-Hant" => "zh-Hant",
        _ => "pt-BR",
    };
    out.replacen("<html lang=\"pt-BR\">", &format!("<html lang=\"{lang_attr}\">"), 1)
}

pub fn localize_html(html: &str) -> String {
    localize_html_in(html, &current_lang())
}

/// The Portuguese source and every translation of a text (challenge verification
/// accepts the text shown in any app language).
pub fn variants(text: &str) -> Vec<String> {
    let t = text.trim();
    match ENTRIES.iter().find(|e| e.0 == t) {
        Some(e) => vec![e.0.to_string(), e.1.to_string(), e.2.to_string(), e.3.to_string()],
        None => vec![t.to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_lists_and_html() {
        assert_eq!(tr_msg_in("Regra 'Jogos' salva com sucesso!", "en-US"), "Rule 'Jogos' saved!");
        assert_eq!(tr_msg_in("Relógio do sistema adiantado em 2 h", "en-US"), "System clock moved forward by 2 h");
        assert_eq!(
            tr_msg_in("Anti-Burla desligado sem o desafio; Regra 'X' apagada", "zh-Hans"),
            "未完成挑战就关闭了防绕过; 规则“X”被删除"
        );
        assert_eq!(tr_msg_in("Conflito: O app 'aether' está na lista branca e num grupo de bloqueio (A, B).", "en-US"),
            "Conflict: The app 'aether' is in a whitelist and in a block group (A, B).");
        assert_eq!(tr_msg_in("Educacional", "zh-Hant"), "教育");
        assert_eq!(tr_msg_in("qualquer coisa", "en-US"), "qualquer coisa");
        assert_eq!(tr_msg_in("Regra 'x' salva com sucesso!", "pt-BR"), "Regra 'x' salva com sucesso!");
        let html = localize_html_in("<html lang=\"pt-BR\"><h1>Site Indisponível</h1><span>Status de segurança:</span></html>", "en-US");
        assert!(html.contains("Site Unavailable") && html.contains("Security status:") && html.contains("lang=\"en\""));
        assert_eq!(variants(crate::engine::STAYFOCUSD_CHALLENGE_TEXT).len(), 4);
    }
}

#[cfg(test)]
mod challenge_msg_tests {
    #[test]
    fn strength_messages_translate() {
        let msg = "Texto fácil demais (\"abc abc…\"): Muitas palavras repetidas.";
        let en = super::tr_msg_in(msg, "en-US");
        assert!(en.starts_with("Text too easy"), "{en}");
        assert!(en.contains("Too many repeated words."), "{en}");
    }
}

#[cfg(test)]
mod pill_word_tests {
    #[test]
    fn single_pill_words_do_not_leak_into_pages() {
        // A sentence with its own entry is translated as a whole...
        assert_eq!(
            super::localize_html_in("<p>Bloqueado pelo filtro de nome \"x\"</p>", "en-US"),
            "<p>Blocked by the name filter \"x\"</p>"
        );
        // ...but the bare pill word never replaces a piece of another sentence.
        let html = "<p>Bloqueado agora mesmo</p>";
        assert_eq!(super::localize_html_in(html, "en-US"), html);
        assert_eq!(super::tr_msg_in("Bloqueado", "en-US"), "Blocked");
        assert_eq!(super::tr_msg_in("Filtros", "zh-Hans"), "过滤器");
        assert_eq!(super::tr_msg_in("Sensibilidade", "en-US"), "Sensitivity");
        assert_eq!(super::tr_msg_in("Só explícito", "en-US"), "Explicit only");
        assert_eq!(super::tr_msg_in("Equilibrado", "zh-Hans"), "均衡");
        assert_eq!(super::tr_msg_in("Rigoroso", "zh-Hant"), "嚴格");
    }

    #[test]
    fn db_busy_message_has_all_translations() {
        let pt = crate::attempts::DB_BUSY_MESSAGE;
        assert_eq!(super::tr_msg_in(pt, "pt-BR"), pt);
        let en = super::tr_msg_in(pt, "en-US");
        let zh_s = super::tr_msg_in(pt, "zh-Hans");
        let zh_t = super::tr_msg_in(pt, "zh-Hant");
        assert_ne!(en, pt);
        assert_ne!(zh_s, pt);
        assert_ne!(zh_t, pt);
        assert_ne!(zh_s, zh_t);
    }
}
