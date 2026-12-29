-- Single-primary Redis. The same request may be retried after a connection reset.
local slot = redis.call('GET', KEYS[1])
if slot == ARGV[1] or string.sub(slot or '', 1, #ARGV[1] + 1) == ARGV[1] .. '|' then return 1 end
if ARGV[8] ~= '' then
    local mobile = redis.call('GET', KEYS[4])
    local source, source_expiry = string.match(mobile or '', '^([^|]+)|(%d+)|')
    if source ~= ARGV[8] or tonumber(source_expiry) <= tonumber(ARGV[7]) or redis.call('EXISTS', 'eim:revoked:' .. source) == 1 then
        return 0
    end
end
local access, expires, refresh = string.match(slot or '', '^([^|]+)|(%d+)|([^|]*)')
local family = string.match(slot or '', '^[^|]+|%d+|[^|]*|([^|]+)$') or access
if ARGV[3] ~= '' then
    if refresh ~= ARGV[3] or redis.call('GET', 'eim:refresh:' .. refresh) ~= ARGV[2] then
        return 0
    end
end
if ARGV[3] == '' then family = ARGV[4] end
local ttl = tonumber(ARGV[5])
local lifetime = tonumber(ARGV[6])
redis.call('SADD', KEYS[3], ARGV[4])
redis.call('EXPIRE', KEYS[3], ttl * 2)
redis.call('SET', KEYS[2], ARGV[2], 'EX', lifetime)
if access and ARGV[3] == '' then
    redis.call('SET', 'eim:revoked:' .. access, '1', 'EX', math.max(1, tonumber(expires) - tonumber(ARGV[7])))
    redis.call('SREM', KEYS[3], access)
end
if refresh and refresh ~= '' then redis.call('DEL', 'eim:refresh:' .. refresh) end
local index = 'eim:family-access:' .. family
local refresh_jti = string.match(ARGV[1], '|([^|]+)$')
redis.call('ZREMRANGEBYSCORE', index, '-inf', tonumber(ARGV[7]))
if access and ARGV[3] ~= '' and tonumber(expires) > tonumber(ARGV[7]) then
    redis.call('ZADD', index, tonumber(expires), access)
    redis.call('SET', 'eim:family:' .. access, family, 'EX', tonumber(expires) - tonumber(ARGV[7]))
end
redis.call('ZADD', index, tonumber(ARGV[7]) + ttl, ARGV[4])
redis.call('EXPIRE', index, ttl)
redis.call('SET', 'eim:family:' .. ARGV[4], family, 'EX', ttl)
redis.call('SET', 'eim:family:' .. refresh_jti, family, 'EX', lifetime)
redis.call('SET', KEYS[1], ARGV[1] .. '|' .. family, 'EX', math.max(ttl, lifetime))
return 1
