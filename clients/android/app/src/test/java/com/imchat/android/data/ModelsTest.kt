package com.imchat.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelsTest {
    @Test
    fun parseLoginKeepsUserAndMfaFlags() {
        val json = JSONObject(
            """
            {
              "token": "tok_123",
              "expires_at": 1700000000,
              "user": {
                "id": "u1",
                "username": "zhangsan",
                "display_name": "张三",
                "department": "研发部",
                "roles": ["employee", "kb_reader"]
              },
              "mfa_bind_required": true,
              "mfa_bind_prompts_remaining": 3
            }
            """.trimIndent()
        )
        val result = parseLogin(json)
        assertEquals("tok_123", result.token)
        assertEquals("张三", result.user.name)
        assertEquals("研发部", result.user.department)
        assertEquals(listOf("employee", "kb_reader"), result.roles)
        assertTrue(result.mfaBindRequired)
        assertEquals(3, result.promptsRemaining)
    }

    @Test
    fun parseConversationAndMessage() {
        val conv = parseConversation(
            JSONObject(
                """
                {
                  "id": "c1",
                  "kind": "group",
                  "title": "项目群",
                  "members": ["u1", "u2", "u3"],
                  "owner": "u1",
                  "admins": ["u2"],
                  "unread": 2,
                  "last_seq": 10,
                  "last_msg_ts": 1700000000123
                }
                """.trimIndent()
            )
        )
        assertTrue(conv.isGroup)
        assertEquals(3, conv.members.size)
        assertEquals("u2", conv.admins.first())

        val msg = parseMessage(
            JSONObject(
                """
                {
                  "msg_id": "m1",
                  "conv_id": "c1",
                  "seq": 10,
                  "sender_id": "u2",
                  "ts": 1700000000123,
                  "payload": {
                    "text": "请查看文件",
                    "file": {"file_id": "f1", "name": "方案.pdf", "size": 2048, "mime": "application/pdf"},
                    "quote": {"sender_name": "张三", "text": "原始消息"}
                  }
                }
                """.trimIndent()
            ),
            "c1",
        )
        assertEquals("m1", msg.msgId)
        assertEquals("请查看文件", msg.payload.text)
        assertNotNull(msg.payload.file)
        assertEquals("方案.pdf", msg.payload.file?.name)
        assertEquals("张三", msg.payload.quote?.senderName)
    }

    @Test
    fun parseMeetingAndKbVisibility() {
        val meeting = parseMeeting(
            JSONObject(
                """
                {
                  "id": "mt1",
                  "meeting_no": "M-001",
                  "title": "周会",
                  "start_at": 1700000000000,
                  "end_at": 1700003600000,
                  "location_type": "online",
                  "status": "scheduled",
                  "organizer": {"user_id": "u1", "name": "张三"},
                  "participants": [{"user_id": "u2", "name": "李四"}]
                }
                """.trimIndent()
            )
        )
        assertEquals("周会", meeting.title)
        assertEquals("张三", meeting.organizer.name)
        assertEquals(1, meeting.participants.size)

        val doc = parseKbDoc(
            JSONObject(
                """
                {
                  "doc_id": "d1",
                  "name": "员工手册",
                  "chunk_count": 12,
                  "visibility": {"mode": "roles", "role_ids": ["hr", "employee"]}
                }
                """.trimIndent()
            )
        )
        assertEquals("roles", doc.visibilityMode)
        assertEquals(listOf("hr", "employee"), doc.visibleRoles)
        assertFalse(doc.name.isBlank())
    }

    @Test
    fun parseNotificationReadState() {
        val unread = parseNotification(JSONObject("""{"notification_id":"n1","title":"公告","created_at":100}"""))
        assertFalse(unread.read)
        val read = parseNotification(JSONObject("""{"notification_id":"n2","title":"公告","created_at":100,"read_at":200}"""))
        assertTrue(read.read)
    }
}
