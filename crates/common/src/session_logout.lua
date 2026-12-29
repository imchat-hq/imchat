local slot = redis.call('GET', KEYS[1])
local access, expiry, refresh = string.match(slot or '', '^([^|]+)|(%d+)|([^|]*)')
if not access then return 0 end
local family = string.match(slot, '^[^|]+|%d+|[^|]*|([^|]+)$')
local credential = ARGV[1]
if access ~= credential and refresh ~= credential then
    if not family or redis.call('GET', 'eim:family:' .. credential) ~= family then return 0 end
end
local now = tonumber(ARGV[2])
if family then
    local index = 'eim:family-access:' .. family
    local members = redis.call('ZRANGEBYSCORE', index, now, '+inf', 'WITHSCORES')
    for i = 1, #members, 2 do
        redis.call('SET', 'eim:revoked:' .. members[i], '1', 'EX', math.max(1, tonumber(members[i+1]) - now))
        redis.call('SREM', KEYS[2], members[i])
    end
    redis.call('DEL', index)
end
redis.call('SET', 'eim:revoked:' .. access, '1', 'EX', math.max(1, tonumber(expiry) - now))
redis.call('SREM', KEYS[2], access)
if refresh ~= '' then redis.call('DEL', 'eim:refresh:' .. refresh) end
redis.call('DEL', KEYS[1])
return 1
