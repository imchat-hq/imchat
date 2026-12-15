# LDAP Docker 验收补测

2026 年 12 月 15 日，单机 Docker 测试环境。对应全量验收报告中的 TC-AUTH-01 企业 LDAP 登录和 TC-AUTH-08 组织同步。

## 目录环境

在独立 Docker 内部网络 `imchat-ldap-qa-net` 中启动 `imchat-ldap-qa`。目录使用 Debian Bookworm 的 OpenLDAP 2.5.13，测试基准 DN 为 `dc=imchat,dc=test`，容器内地址为 `ldaps://imchat-ldap-qa:1636`，未映射宿主机端口。仅装载合成人员和部门。目录数据独立保存，重启容器后复测通过。

| 项目 | 实际结果 |
| --- | --- |
| LDAPS | 同网络的独立客户端通过测试 CA 与主机名校验 |
| 账号验证 | 正确凭据可绑定，错误凭据返回 LDAP 49 |
| 查询 | 返回测试账号 UID、部门和邮件字段 |
| 目录变更 | 通过 LDAP 新增工程部门测试账号，随后可查询和绑定，普通账号读取不到密码字段 |
| 重启 | 持久化目录保留新增人员，全部连接与查询用例重新通过 |

## IM-Chat 应用接入

从当前测试部署的 `imchat-test:local` 镜像启动独立认证容器，与 LDAP 加入同一网络。试验配置指定 `primary = "ldap"`。认证进程启动时退出，返回“不支持的认证 provider: ldap”。已复核 `crates/auth-service/src/auth/service.rs` 中的 provider 构建逻辑，当前注册了 `local` 和 `mock_ldap`。管理端 LDAP 参数保存没有为认证进程提供真实 LDAP 登录和目录同步能力。

**结论**　OpenLDAP 环境通过补测，TC-AUTH-01 和 TC-AUTH-08 的 IM-Chat 端到端判定仍为未通过。保留容器和测试数据供真实 provider 实现后复验。测试完成后，员工端和管理端健康检查均返回 HTTP 200。

服务器侧脚本及记录位于 `~/imchat-test/qa-ldap-1215`。其中 `verify.sh` 重跑目录能力测试，`verify-imchat.sh` 重现当前镜像的配置拒绝，`qa-final.log` 与 `restart-check.log` 保存本轮证据。
